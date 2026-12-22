# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Isolated multi-account profile registry, OS keyring storage, and OAuth2/ADC
credential management for the Colab Dashboard Python sidecar.
"""

from __future__ import annotations

import json
import logging
import os
import shutil
import urllib.error
import urllib.parse
import urllib.request
import uuid
import webbrowser
from dataclasses import dataclass
from datetime import UTC, datetime
from importlib import resources
from pathlib import Path
from typing import Any

from colab_bridge.keyring_adapter import KeyringAdapter, SystemKeyringAdapter
from colab_bridge.protocol import RpcErrorCode, RpcHandlerError

logger = logging.getLogger(__name__)

KEYRING_SERVICE_PREFIX = "colab-dashboard"
KEYRING_USERNAME = "oauth_token"
DEFAULT_CLI_KEYRING_SERVICE = "google-colab-cli"
DEFAULT_CLI_KEYRING_USERNAME = "oauth_token"
DEFAULT_CLI_CONFIG_DIR = Path.home() / ".config" / "colab-cli"
OAUTH_ORIGIN = "https://oauth2.googleapis.com/"
TOKENINFO_URL = OAUTH_ORIGIN + "tokeninfo"
TOKENINFO_TIMEOUT_SECONDS = 8.0


@dataclass
class _PendingOAuthFlow:
    """In-memory state for an interactive browser OAuth 2.0 flow."""

    flow: Any
    label: str


def _default_state_dir() -> Path:
    """Resolve the persistent config directory for Colab Dashboard profiles."""
    override = os.getenv("COLAB_DASHBOARD_STATE_DIR")
    if override and override.strip():
        return Path(override).expanduser()
    return Path.home() / ".config" / "colab-dashboard"


def _utc_now_iso() -> str:
    """Return the current UTC timestamp formatted as ISO-8601."""
    return datetime.now(UTC).replace(microsecond=0).isoformat().replace("+00:00", "Z")


def _keyring_service_for_profile(profile_id: str) -> str:
    """Build the isolated OS keyring service key ``colab-dashboard:<id>``."""
    return f"{KEYRING_SERVICE_PREFIX}:{profile_id}"


def _load_oauth_client_config() -> dict[str, Any]:
    """Load the OAuth 2.0 client configuration bundled with ``google-colab-cli``."""
    custom_path = Path.home() / ".colab-cli-oauth-config.json"
    if custom_path.is_file():
        return json.loads(custom_path.read_text(encoding="utf-8"))

    try:
        resource = resources.files("colab_cli").joinpath("oauth_config.json")
        if resource.is_file():
            return json.loads(resource.read_text(encoding="utf-8"))
    except Exception as exc:
        logger.warning("Failed to load bundled colab_cli oauth_config.json: %s", exc)

    raise RpcHandlerError(
        RpcErrorCode.DEPENDENCY_UNAVAILABLE,
        "OAuth client configuration not found in google-colab-cli installation",
    )


def _refresh_credentials(creds: Any) -> None:
    """Use the same handshake recovery for token refresh as for Colab requests."""
    from google.auth.transport.requests import Request

    from colab_bridge.transport import GoogleHTTPSAdapter

    request = Request()
    with request.session as session:
        session.mount(OAUTH_ORIGIN, GoogleHTTPSAdapter())
        creds.refresh(request)


def _fetch_email_from_access_token(access_token: str | None) -> str | None:
    """Best-effort lookup of the authenticated Google email via tokeninfo."""
    if not access_token:
        return None
    query = urllib.parse.urlencode({"access_token": access_token})
    url = f"{TOKENINFO_URL}?{query}"
    try:
        with urllib.request.urlopen(url, timeout=TOKENINFO_TIMEOUT_SECONDS) as resp:
            payload = json.loads(resp.read().decode("utf-8"))
        email = payload.get("email")
        return email if isinstance(email, str) and email else None
    except (urllib.error.URLError, TimeoutError, ValueError, OSError) as exc:
        logger.debug("Tokeninfo email lookup skipped: %s", exc)
        return None


class AuthStore:
    """Manages multiple isolated Google Colab account profiles on one host.

    Profile metadata is stored in ``profiles.json`` under the dashboard state
    directory, while each profile's OAuth token is stored under its own OS
    keyring service ``colab-dashboard:<profile_id>`` and its session cache lives
    in ``sessions_<profile_id>.json``.
    """

    def __init__(
        self,
        state_dir: Path | None = None,
        keyring_adapter: KeyringAdapter | None = None,
        default_cli_dir: Path | None = None,
    ) -> None:
        """Initialize the account store with optional test overrides."""
        self.state_dir: Path = state_dir if state_dir is not None else _default_state_dir()
        self.state_dir.mkdir(parents=True, exist_ok=True)
        self._profiles_path: Path = self.state_dir / "profiles.json"
        self._keyring: KeyringAdapter = keyring_adapter or SystemKeyringAdapter()
        self._default_cli_dir: Path = default_cli_dir or DEFAULT_CLI_CONFIG_DIR
        self._pending_flows: dict[str, _PendingOAuthFlow] = {}

    def session_store_path(self, account_id: str) -> Path:
        """Return the isolated ``sessions_<profile_id>.json`` file path."""
        return self.state_dir / f"sessions_{account_id}.json"

    def _load_profiles(self) -> list[dict[str, Any]]:
        """Read all stored profile dictionaries from disk."""
        if not self._profiles_path.is_file():
            return []
        try:
            raw = json.loads(self._profiles_path.read_text(encoding="utf-8"))
            if isinstance(raw, list):
                return [item for item in raw if isinstance(item, dict)]
        except (OSError, json.JSONDecodeError) as exc:
            logger.warning("Failed to read profiles.json: %s", exc)
        return []

    def _save_profiles(self, profiles: list[dict[str, Any]]) -> None:
        """Atomically persist the profile registry to disk."""
        self.state_dir.mkdir(parents=True, exist_ok=True)
        tmp_path = self._profiles_path.with_suffix(".json.tmp")
        tmp_path.write_text(
            json.dumps(profiles, indent=2, ensure_ascii=False),
            encoding="utf-8",
        )
        os.replace(tmp_path, self._profiles_path)

    def get_profile(self, account_id: str) -> dict[str, Any]:
        """Look up a profile by UUID or raise ``NOT_FOUND``."""
        for profile in self._load_profiles():
            if profile.get("id") == account_id:
                return profile
        raise RpcHandlerError(
            RpcErrorCode.NOT_FOUND,
            f"Account profile '{account_id}' not found",
        )

    def _read_default_cli_token(self) -> str | None:
        """Read the existing ``google-colab-cli`` OAuth token from keyring or legacy disk."""
        try:
            token = self._keyring.get_password(
                DEFAULT_CLI_KEYRING_SERVICE,
                DEFAULT_CLI_KEYRING_USERNAME,
            )
            if token:
                return token
        except Exception as exc:
            logger.debug("Default CLI keyring lookup failed: %s", exc)

        legacy_token = self._default_cli_dir / "token.json"
        if legacy_token.is_file():
            try:
                content = legacy_token.read_text(encoding="utf-8").strip()
                if content:
                    return content
            except OSError as exc:
                logger.debug("Legacy CLI token read failed: %s", exc)
        return None

    def list_accounts(self) -> dict[str, Any]:
        """Return all registered profiles plus default CLI import availability."""
        return {
            "accounts": self._load_profiles(),
            "default_cli_available": self._read_default_cli_token() is not None,
        }

    def import_default_cli(self, label: str | None = None) -> dict[str, Any]:
        """Import the default ``google-colab-cli`` account into an isolated profile."""
        token_json = self._read_default_cli_token()
        if not token_json:
            raise RpcHandlerError(
                RpcErrorCode.AUTH_REQUIRED,
                "No default google-colab-cli OAuth token found in OS keyring or config",
            )

        email = self._resolve_email_from_token_json(token_json)
        profile_id = uuid.uuid4().hex[:12]
        self._keyring.set_password(
            _keyring_service_for_profile(profile_id),
            KEYRING_USERNAME,
            token_json,
        )

        # Copy existing CLI sessions into the isolated profile cache if present.
        default_sessions = self._default_cli_dir / "sessions.json"
        if default_sessions.is_file():
            try:
                shutil.copyfile(default_sessions, self.session_store_path(profile_id))
            except OSError as exc:
                logger.warning("Could not copy default CLI sessions.json: %s", exc)

        resolved_label = (label or "").strip() or (
            email.split("@")[0] if email else "Colab CLI Default"
        )
        profile = {
            "id": profile_id,
            "label": resolved_label,
            "email": email,
            "auth_method": "oauth2",
            "imported_from_default_cli": True,
            "created_at": _utc_now_iso(),
        }
        profiles = self._load_profiles()
        profiles.append(profile)
        self._save_profiles(profiles)
        return profile

    def start_oauth(self, label: str, open_browser: bool = True) -> dict[str, Any]:
        """Start a browser OAuth 2.0 consent flow for a new isolated profile."""
        clean_label = label.strip()
        if not clean_label:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'label' must be a non-empty string",
            )

        try:
            from colab_cli.auth import PUBLIC_SCOPES, REMOTE_REDIRECT_URI
            from google_auth_oauthlib.flow import InstalledAppFlow

            from colab_bridge.transport import GoogleHTTPSAdapter
        except ImportError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                f"google-colab-cli OAuth dependencies unavailable: {exc}",
            ) from exc

        client_config = _load_oauth_client_config()
        flow = InstalledAppFlow.from_client_config(client_config, PUBLIC_SCOPES)
        flow.oauth2session.mount(OAUTH_ORIGIN, GoogleHTTPSAdapter())
        flow.redirect_uri = REMOTE_REDIRECT_URI
        auth_url, _ = flow.authorization_url(prompt="consent", token_usage="remote")

        flow_id = uuid.uuid4().hex
        self._pending_flows[flow_id] = _PendingOAuthFlow(flow=flow, label=clean_label)

        browser_opened = False
        if open_browser:
            try:
                browser_opened = bool(webbrowser.open(auth_url))
            except Exception as exc:
                logger.warning("Failed to open system browser for OAuth: %s", exc)

        return {
            "flow_id": flow_id,
            "auth_url": auth_url,
            "browser_opened": browser_opened,
        }

    def complete_oauth(self, flow_id: str, authorization_code: str) -> dict[str, Any]:
        """Exchange a copied OAuth 2.0 authorization code and store the new profile."""
        code = authorization_code.strip()
        if not code:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'authorization_code' must be non-empty",
            )

        pending = self._pending_flows.pop(flow_id, None)
        if pending is None:
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"No pending OAuth flow found for flow_id '{flow_id}'",
            )

        try:
            pending.flow.oauth2session.scope = None
            token = pending.flow.fetch_token(code=code)
            pending.flow.oauth2session.scope = token.get("scope")
            creds = pending.flow.credentials
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.AUTH_REQUIRED,
                f"Failed to exchange OAuth authorization code: {exc}",
            ) from exc

        profile_id = uuid.uuid4().hex[:12]
        token_json = creds.to_json()
        self._keyring.set_password(
            _keyring_service_for_profile(profile_id),
            KEYRING_USERNAME,
            token_json,
        )
        email = _fetch_email_from_access_token(getattr(creds, "token", None))
        profile = {
            "id": profile_id,
            "label": pending.label,
            "email": email,
            "auth_method": "oauth2",
            "imported_from_default_cli": False,
            "created_at": _utc_now_iso(),
        }
        profiles = self._load_profiles()
        profiles.append(profile)
        self._save_profiles(profiles)
        return profile

    def add_adc_account(self, label: str) -> dict[str, Any]:
        """Register an account profile backed by Google Application Default Credentials."""
        clean_label = label.strip()
        if not clean_label:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'label' must be a non-empty string",
            )

        creds = self._acquire_adc_credentials()
        email = _fetch_email_from_access_token(getattr(creds, "token", None))
        profile_id = uuid.uuid4().hex[:12]
        profile = {
            "id": profile_id,
            "label": clean_label,
            "email": email,
            "auth_method": "adc",
            "imported_from_default_cli": False,
            "created_at": _utc_now_iso(),
        }
        profiles = self._load_profiles()
        profiles.append(profile)
        self._save_profiles(profiles)
        return profile

    def update_label(self, account_id: str, label: str) -> dict[str, Any]:
        """Update the user-facing display label of an existing profile."""
        clean_label = label.strip()
        if not clean_label:
            raise RpcHandlerError(
                RpcErrorCode.INVALID_PARAMS,
                "Parameter 'label' must be non-empty",
            )
        profiles = self._load_profiles()
        for profile in profiles:
            if profile.get("id") == account_id:
                profile["label"] = clean_label
                self._save_profiles(profiles)
                return profile
        raise RpcHandlerError(
            RpcErrorCode.NOT_FOUND,
            f"Account profile '{account_id}' not found",
        )

    def remove_account(self, account_id: str) -> dict[str, Any]:
        """Delete a profile, its OS keyring token, and its isolated session cache."""
        profiles = self._load_profiles()
        remaining = [p for p in profiles if p.get("id") != account_id]
        if len(remaining) == len(profiles):
            raise RpcHandlerError(
                RpcErrorCode.NOT_FOUND,
                f"Account profile '{account_id}' not found",
            )

        removed_credential = False
        service = _keyring_service_for_profile(account_id)
        try:
            existing = self._keyring.get_password(service, KEYRING_USERNAME)
            if existing is not None:
                self._keyring.delete_password(service, KEYRING_USERNAME)
                removed_credential = True
        except Exception as exc:
            logger.warning("Failed deleting keyring credential for %s: %s", account_id, exc)

        sessions_file = self.session_store_path(account_id)
        for path in (sessions_file, Path(f"{sessions_file}.lock")):
            if path.is_file():
                try:
                    path.unlink()
                except OSError as exc:
                    logger.warning("Failed removing session cache %s: %s", path, exc)

        self._save_profiles(remaining)
        return {
            "account_id": account_id,
            "removed_credential": removed_credential,
        }

    def get_authorized_session(self, account_id: str) -> Any:
        """Build an authorized ``google.auth.transport.requests.AuthorizedSession``."""
        profile = self.get_profile(account_id)
        auth_method = profile.get("auth_method", "oauth2")

        try:
            from google.auth.transport.requests import AuthorizedSession
            from google.oauth2.credentials import Credentials
        except ImportError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                f"google-auth library unavailable: {exc}",
            ) from exc

        if auth_method == "adc":
            creds = self._acquire_adc_credentials()
            return AuthorizedSession(creds)

        service = _keyring_service_for_profile(account_id)
        token_json = self._keyring.get_password(service, KEYRING_USERNAME)
        if not token_json:
            raise RpcHandlerError(
                RpcErrorCode.AUTH_REQUIRED,
                f"Stored OAuth token missing for account '{profile.get('label', account_id)}'",
            )

        try:
            creds = Credentials.from_authorized_user_info(json.loads(token_json))
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.AUTH_REQUIRED,
                f"Corrupted OAuth token for account '{account_id}': {exc}",
            ) from exc

        if not creds.valid:
            if creds.expired and creds.refresh_token:
                try:
                    _refresh_credentials(creds)
                    self._keyring.set_password(service, KEYRING_USERNAME, creds.to_json())
                except Exception as exc:
                    label = profile.get("label", account_id)
                    raise RpcHandlerError(
                        RpcErrorCode.AUTH_REQUIRED,
                        f"OAuth token refresh failed for '{label}': {exc}",
                    ) from exc
            else:
                label = profile.get("label", account_id)
                raise RpcHandlerError(
                    RpcErrorCode.AUTH_REQUIRED,
                    f"OAuth credentials expired for '{label}'; please re-authenticate",
                )

        return AuthorizedSession(creds)

    def create_colab_client(self, account_id: str) -> Any:
        """Instantiate a ``colab_cli.client.Client`` bound to an isolated profile."""
        try:
            from colab_cli.client import Client, Prod

            from colab_bridge.transport import GoogleHTTPSAdapter
        except ImportError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                f"google-colab-cli client unavailable: {exc}",
            ) from exc

        session = self.get_authorized_session(account_id)
        env = Prod()
        session.mount(f"{env.domain}/", GoogleHTTPSAdapter())
        return Client(env, session)

    def fetch_usage(self, account_id: str | None = None) -> dict[str, Any]:
        """Fetch Compute Unit balance and hourly burn rate for one or all profiles."""
        if account_id is not None:
            targets = [self.get_profile(account_id)]
        else:
            targets = self._load_profiles()

        usages: list[dict[str, Any]] = []
        errors: list[dict[str, str]] = []
        for profile in targets:
            pid = str(profile["id"])
            try:
                client = self.create_colab_client(pid)
                info = client.get_consumption_user_info()
                usages.append(
                    {
                        "account_id": pid,
                        "paid_compute_units_balance": float(info.paid_compute_units_balance),
                        "consumption_rate_hourly": float(info.consumption_rate_hourly),
                        "assignments_count": int(info.assignments_count),
                    }
                )
            except Exception as exc:
                errors.append({"account_id": pid, "message": str(exc)})

        return {"usages": usages, "errors": errors}

    def _resolve_email_from_token_json(self, token_json: str) -> str | None:
        """Refresh token if needed and resolve the Google email address."""
        try:
            from google.oauth2.credentials import Credentials

            creds = Credentials.from_authorized_user_info(json.loads(token_json))
            if not creds.valid and creds.expired and creds.refresh_token:
                _refresh_credentials(creds)
            return _fetch_email_from_access_token(getattr(creds, "token", None))
        except Exception as exc:
            logger.debug("Could not resolve email from imported token: %s", exc)
            return None

    def _acquire_adc_credentials(self) -> Any:
        """Acquire and refresh Google Application Default Credentials."""
        try:
            import google.auth
            from colab_cli.auth import PUBLIC_SCOPES
        except ImportError as exc:
            raise RpcHandlerError(
                RpcErrorCode.DEPENDENCY_UNAVAILABLE,
                f"google-auth ADC dependencies unavailable: {exc}",
            ) from exc

        try:
            creds, _ = google.auth.default(scopes=list(PUBLIC_SCOPES))
            if not creds.valid:
                _refresh_credentials(creds)
            return creds
        except Exception as exc:
            raise RpcHandlerError(
                RpcErrorCode.AUTH_REQUIRED,
                "No valid Application Default Credentials found. "
                f"Run 'gcloud auth application-default login' first ({exc}).",
            ) from exc
