#!/usr/bin/env python3
"""Explicit operator-authorized one-turn native Ebo local-model host.

This bridge is deliberately limited to an already installed checkpoint and
one exact prepared LocalChat operation. It is not a general credential store,
a durable grant verifier, a retry mechanism, or an agent runtime.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess


def canonical(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":")).encode()


def digest(value):
    return hashlib.sha256(canonical(value)).hexdigest()


def run(plan, checkpoint_ref, checkpoint, model, ebo, grant_id, device, timeout):
    transport = plan["transport"]
    if not (
        plan["tag"] == "Ready" and plan["grantRequired"] is True
        and plan["adapter"] == "local" and transport["kind"] == "LocalChat"
        and plan["model"] == model and transport["checkpointRef"] == checkpoint_ref
        and plan["transportDigest"] == digest(transport)
        and re.fullmatch(r"[A-Za-z0-9_.:-]{1,128}", grant_id)
    ):
        raise ValueError("local route, authorization or prepared fingerprint does not match")
    if not checkpoint.is_dir() or not (checkpoint / "config.json").is_file():
        raise ValueError("local checkpoint unavailable")
    if not 1 <= transport["maxOutputTokens"] <= 4096 or not 1 <= transport["maxInputTokens"] <= 65536:
        raise ValueError("invalid token bounds")
    user = transport["user"]
    if not user or "\r" in user or "\n" in user or "\0" in user or user.strip() != user or user in ("/exit", "/reset"):
        raise ValueError("unsupported local chat input")
    command = [
        str(ebo), "chat", str(checkpoint), "--device", device, "--stats",
        "--temperature", "0", "--max-tokens", str(transport["maxOutputTokens"]),
        "--context", str(transport["maxInputTokens"]),
    ]
    if transport["system"]:
        command += ["--system", transport["system"]]
    status = "failed"
    text = ""
    output_tokens = None
    diagnostic = "local-process-failed"
    exit_code = None
    try:
        response = subprocess.run(
            command, input=user + "\n", text=True, capture_output=True, timeout=timeout
        )
        exit_code = response.returncode
        stats = re.findall(
            r"^\[(\d+) tokens, first after [^,]+, then [^,]+, context \d+/\d+, device (Metal|Cpu)\]$",
            response.stderr, flags=re.MULTILINE,
        )
        if response.returncode == 0 and len(stats) != 1:
            diagnostic = "statistics-unavailable"
        if response.returncode == 0 and len(stats) == 1:
            count, reported = stats[0]
            if reported.lower() != device.lower():
                diagnostic = "device-mismatch"
            if reported.lower() == device.lower():
                output_tokens = int(count)
                if output_tokens <= transport["maxOutputTokens"]:
                    text = response.stdout.removesuffix("\n")
                    if len(text.encode()) <= transport["maxResponseBytes"]:
                        status = "incomplete" if output_tokens == transport["maxOutputTokens"] else "completed"
                        diagnostic = ""
                    else:
                        text = ""
                        diagnostic = "response-byte-limit"
    except subprocess.TimeoutExpired:
        # No implicit CPU/device/model fallback, no raw diagnostics or retry.
        diagnostic = "local-timeout"
    receipt_id = "local-" + digest([plan["requestDigest"], plan["transportDigest"], status, text, output_tokens])[:48]
    return {
        "requestId": plan["requestId"],
        "requestDigest": plan["requestDigest"],
        "transportDigest": plan["transportDigest"],
        "adapter": plan["adapter"],
        "model": plan["model"],
        "grantId": grant_id,
        "responseId": receipt_id,
        "status": status,
        "text": text,
        # The current CLI's one-turn report gives output tokens and
        # resident context, not a separate exact input token count.
        "inputTokens": None,
        "outputTokens": output_tokens,
        "diagnostic": diagnostic,
        "exitCode": exit_code,
    }


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("plan", type=Path, help="portable plan emitted by Ebo")
    parser.add_argument("--checkpoint", type=Path, required=True)
    parser.add_argument("--checkpoint-ref", required=True)
    parser.add_argument("--model", required=True)
    parser.add_argument("--ebo", type=Path, required=True)
    parser.add_argument("--grant-id", required=True, help="explicit local operator authorization identity")
    parser.add_argument("--device", choices=("cpu", "metal"), required=True)
    parser.add_argument("--timeout", type=int, default=120)
    args = parser.parse_args()
    plan = json.loads(args.plan.read_text())
    receipt = run(
        plan, args.checkpoint_ref, args.checkpoint, args.model, args.ebo,
        args.grant_id, args.device, args.timeout,
    )
    print(json.dumps(receipt, ensure_ascii=False, sort_keys=True))


if __name__ == "__main__":
    main()
