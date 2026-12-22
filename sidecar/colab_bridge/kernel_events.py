# SPDX-License-Identifier: MIT
# Copyright (c) 2026 Colab-Dashboard Contributors. All rights reserved.

"""Pure conversions from Jupyter nbformat outputs and raw IOPub messages
into typed ``kernel_output`` events streamed to the desktop shell.
"""

from __future__ import annotations

from typing import Any


def normalize_output_to_event(
    *,
    stream_id: str,
    cell_id: str,
    account_id: str,
    session: str,
    output: dict[str, Any],
) -> dict[str, Any] | None:
    """Convert a Jupyter nbformat output dict into a typed ``kernel_output`` event."""
    out_type = output.get("output_type")
    base: dict[str, Any] = {
        "stream_id": stream_id,
        "cell_id": cell_id,
        "account_id": account_id,
        "session": session,
    }

    if out_type == "stream":
        stream_name = output.get("name", "stdout")
        kind = "stderr" if stream_name == "stderr" else "stdout"
        raw_text = output.get("text", "")
        text = "".join(raw_text) if isinstance(raw_text, list) else str(raw_text)
        return {**base, "kind": kind, "text": text}

    if out_type == "display_data":
        data = output.get("data")
        return {
            **base,
            "kind": "display_data",
            "data": data if isinstance(data, dict) else {},
            "metadata": output.get("metadata"),
        }

    if out_type == "execute_result":
        data = output.get("data")
        return {
            **base,
            "kind": "execute_result",
            "data": data if isinstance(data, dict) else {},
            "metadata": output.get("metadata"),
            "execution_count": output.get("execution_count"),
        }

    if out_type == "error":
        tb = output.get("traceback")
        tb_list = [str(line) for line in tb] if isinstance(tb, list) else []
        return {
            **base,
            "kind": "error",
            "ename": str(output.get("ename", "Error")),
            "evalue": str(output.get("evalue", "")),
            "traceback": tb_list,
        }

    if out_type == "clear_output":
        return {
            **base,
            "kind": "clear_output",
            "wait": bool(output.get("wait", False)),
        }

    return None


def iopub_message_to_event(
    *,
    stream_id: str,
    cell_id: str,
    account_id: str,
    session: str,
    message: dict[str, Any],
) -> dict[str, Any] | None:
    """Convert a raw Jupyter IOPub WebSocket message into a ``kernel_output`` event."""
    header = message.get("header")
    content = message.get("content")
    if not isinstance(header, dict) or not isinstance(content, dict):
        return None

    msg_type = header.get("msg_type")
    if msg_type == "stream":
        return normalize_output_to_event(
            stream_id=stream_id,
            cell_id=cell_id,
            account_id=account_id,
            session=session,
            output={
                "output_type": "stream",
                "name": content.get("name", "stdout"),
                "text": content.get("text", ""),
            },
        )
    if msg_type in ("display_data", "update_display_data"):
        return normalize_output_to_event(
            stream_id=stream_id,
            cell_id=cell_id,
            account_id=account_id,
            session=session,
            output={
                "output_type": "display_data",
                "data": content.get("data", {}),
                "metadata": content.get("metadata"),
            },
        )
    if msg_type == "execute_result":
        return normalize_output_to_event(
            stream_id=stream_id,
            cell_id=cell_id,
            account_id=account_id,
            session=session,
            output={
                "output_type": "execute_result",
                "data": content.get("data", {}),
                "metadata": content.get("metadata"),
                "execution_count": content.get("execution_count"),
            },
        )
    if msg_type == "error":
        return normalize_output_to_event(
            stream_id=stream_id,
            cell_id=cell_id,
            account_id=account_id,
            session=session,
            output={
                "output_type": "error",
                "ename": content.get("ename", "Error"),
                "evalue": content.get("evalue", ""),
                "traceback": content.get("traceback", []),
            },
        )
    if msg_type == "clear_output":
        return normalize_output_to_event(
            stream_id=stream_id,
            cell_id=cell_id,
            account_id=account_id,
            session=session,
            output={
                "output_type": "clear_output",
                "wait": bool(content.get("wait", False)),
            },
        )
    return None
