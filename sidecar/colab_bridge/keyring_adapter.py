# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""OS keyring credential storage adapter used by the multi-account store."""

from __future__ import annotations

from typing import Protocol


class KeyringAdapter(Protocol):
    """Minimal keyring interface allowing deterministic unit-test injection."""

    def get_password(self, service_name: str, username: str) -> str | None:
        """Return stored secret text or ``None`` if absent."""

    def set_password(self, service_name: str, username: str, password: str) -> None:
        """Persist secret text under ``(service_name, username)``."""

    def delete_password(self, service_name: str, username: str) -> None:
        """Delete stored secret text if present."""


class SystemKeyringAdapter:
    """Default adapter delegating credential storage to the OS keyring."""

    def get_password(self, service_name: str, username: str) -> str | None:
        """Fetch a credential string from the active OS keyring."""
        import keyring

        return keyring.get_password(service_name, username)

    def set_password(self, service_name: str, username: str, password: str) -> None:
        """Store a credential string in the active OS keyring."""
        import keyring

        keyring.set_password(service_name, username, password)

    def delete_password(self, service_name: str, username: str) -> None:
        """Remove a credential string from the active OS keyring."""
        import keyring
        from keyring.errors import PasswordDeleteError

        try:
            keyring.delete_password(service_name, username)
        except PasswordDeleteError:
            return
