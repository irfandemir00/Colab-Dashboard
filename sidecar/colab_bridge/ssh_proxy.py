# SPDX-License-Identifier: MIT
"""OpenSSH ProxyCommand for an existing, account-scoped dashboard session."""

from __future__ import annotations

import shlex
import subprocess
import sys
import time

from colab_bridge.auth_store import AuthStore


def proxy_command(account_id: str, session: str, mode: str) -> str:
    """Keep tokens off argv and user-supplied names out of shell syntax."""
    win = sys.platform == "win32"
    argv = [
        sys.executable.replace("\\", "/") if win else sys.executable,
        "-m",
        "colab_bridge.ssh_proxy",
        account_id.encode().hex(),
        session.encode().hex(),
        mode,
    ]
    return subprocess.list2cmdline(argv) if win else shlex.join(argv)


def run_proxy(store: AuthStore, account_id: str, session: str, mode: str) -> int:
    """Bridge only the selected VM. Never auto-create a CLI session."""
    from colab_cli.commands.ssh import _run_proxy_bridge
    from colab_cli.state import SessionState, StateStore

    store.get_profile(account_id)
    local = StateStore(path=str(store.session_store_path(account_id))).get(session)
    expiry = local.token_expires_at if local else None
    if local is None or (expiry and expiry.timestamp() <= time.time() + 30):
        endpoint = local.endpoint if local else session
        client = store.create_colab_client(account_id)
        active = next((a for a in client.list_assignments() if a.endpoint == endpoint), None)
        if active is None:
            raise RuntimeError("The selected runtime is no longer active.")
        info = active.runtime_proxy_info
        local = SessionState(name=session, endpoint=endpoint, url=info.url, token=info.token)
    return _run_proxy_bridge(local, identity=None, rm=False, mode=mode)


def main() -> int:
    """Reserve stdout for the binary SSH stream."""
    from typer import Exit

    try:
        account, session, mode = sys.argv[1:]
        return run_proxy(
            AuthStore(), bytes.fromhex(account).decode(), bytes.fromhex(session).decode(), mode
        )
    except Exit as exc:
        return exc.exit_code
    except Exception as exc:
        # Never print a traceback containing the runtime URL or a proxy token.
        print(f"Colab SSH proxy failed ({type(exc).__name__}). Refresh sessions.", file=sys.stderr)
        return 1


if __name__ == "__main__":
    raise SystemExit(main())
