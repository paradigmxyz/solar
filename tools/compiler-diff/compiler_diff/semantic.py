"""Runtime differentials for upstream solc semantic tests.

Parses the ``// ----`` expectation blocks in solc's semanticTests corpus,
deploys both compilers' bytecode in an Anvil JSON-RPC node, and compares the
observable result of every call: return/revert bytes, logs, storage roots and
balances. Expected values in the fixture are used to find the action sequence;
the differential compares solc's execution against Solar's execution.

The supported subset handles ordinary ABI-encoded call arguments expressed in
solc's semantic-test notation (words, ``left(...)``/``right(...)``, ``hex\"...\"``
and string byte chunks), ``constructor`` deployments, fallback calls, and the
``balance``/``storageEmpty`` builtins. Unsupported directives fail closed as a
per-test skip with the reason.
"""

from __future__ import annotations

import ast as _ast
import json
import pathlib
import re
import shlex
import shutil
import subprocess
import sys
import time
import unittest
import urllib.error
import urllib.request
from dataclasses import dataclass, field
from typing import Any

from . import suite
from .artifacts import diagnostics

SCHEMA = "solar:semantic-diff@v1"
DEFAULT_CAST = "cast"
DEFAULT_RPC_URL = "http://127.0.0.1:8545"
DEFAULT_TIMEOUT = 120.0
ETHER = 10**18
UINT256_MOD = 1 << 256
ANVIL_SENDER = "0xf39Fd6e51aad88F6F4ce6aB8827279cffFb92266"
TX_GAS = "0x1000000"


def rpc(
    url: str, method: str, params: list[Any], timeout: float, retries: int = 2
) -> dict[str, Any]:
    payload = json.dumps(
        {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
    )
    request = urllib.request.Request(
        url, data=payload.encode(), headers={"Content-Type": "application/json"}
    )
    for attempt in range(retries + 1):
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return json.loads(response.read().decode())
        except (urllib.error.URLError, TimeoutError) as error:
            if attempt >= retries:
                raise RuntimeError(
                    f"JSON-RPC transport error for {method}: {error}"
                ) from error
            time.sleep(0.1 * (attempt + 1))
    raise RuntimeError(f"JSON-RPC transport error for {method}")


def normalize_hex(value: Any) -> str:
    if isinstance(value, str) and value.startswith("0x"):
        return value.lower()
    return "0x"


def revert_data(error: Any) -> str:
    if not isinstance(error, dict):
        return "0x"
    data = error.get("data")
    if isinstance(data, dict):
        data = data.get("data") or data.get("result")
    return normalize_hex(data)


def normalize_log(log: dict[str, Any]) -> dict[str, Any]:
    return {
        "topics": [normalize_hex(topic) for topic in log.get("topics", [])],
        "data": normalize_hex(log.get("data")),
    }


def wait_for_receipt(url: str, tx_hash: str, timeout: float) -> dict[str, Any] | None:
    deadline = time.monotonic() + timeout
    while True:
        receipt = rpc(url, "eth_getTransactionReceipt", [tx_hash], timeout).get(
            "result"
        )
        if receipt:
            return receipt
        if time.monotonic() >= deadline:
            return None
        time.sleep(0.05)


def eth_call(
    url: str,
    address: str,
    calldata: str,
    timeout: float,
    envelope: dict[str, str] | None = None,
) -> dict[str, Any]:
    tx: dict[str, str] = {"to": address, "data": calldata}
    if envelope is not None:
        tx.update(envelope)
    response = rpc(url, "eth_call", [tx, "latest"], timeout)
    if "result" in response:
        return {"status": "ok", "data": normalize_hex(response["result"])}
    return {"status": "revert", "data": revert_data(response.get("error"))}


def send_tx(
    url: str,
    sender: str,
    address: str,
    calldata: str,
    timeout: float,
    value: int = 0,
) -> dict[str, Any]:
    tx: dict[str, Any] = {
        "from": sender,
        "to": address,
        "data": calldata,
        "gas": TX_GAS,
    }
    if value:
        tx["value"] = hex(value)
    response = rpc(url, "eth_sendTransaction", [tx], timeout)
    if "result" not in response:
        return {"status": "rejected", "data": revert_data(response.get("error"))}
    receipt = wait_for_receipt(url, response["result"], timeout)
    if not receipt:
        return {"status": "no-receipt"}
    response = rpc(url, "eth_getProof", [address, [], "latest"], timeout)
    if "error" in response:
        raise RuntimeError(f"eth_getProof for {address} failed: {response['error']}")
    proof = response.get("result")
    if not isinstance(proof, dict) or not isinstance(proof.get("storageHash"), str):
        raise RuntimeError("eth_getProof did not return storageHash")
    return {
        "status": "ok" if receipt.get("status") == "0x1" else "revert",
        "logs": [normalize_log(log) for log in receipt.get("logs", [])],
        "storage": proof["storageHash"].lower(),
    }


SPECIAL_CALL = r"(?:balance|storageEmpty)(?:\s*\(|,|\s*:|\s*->|\s*$)"
CALL_START = re.compile(rf"^(?:[A-Za-z_$][\w$]*\s*\(|\(\s*\)|{SPECIAL_CALL})")
CONTRACT_DECL = re.compile(r"(?m)^\s*(?:abstract\s+)?contract\s+([A-Za-z_$][\w$]*)")
SIGNATURE = re.compile(r"^([A-Za-z_$][\w$]*)\s*\((.*)\)$")
VALUE_SUFFIX = re.compile(r"^(.*?),\s*(\d+)\s+(wei|ether)\s*$")


class Unsupported(ValueError):
    """A semantic-test construct this runner deliberately does not model."""


@dataclass
class Action:
    kind: str
    signature: str
    calldata: bytes
    value: int = 0


@dataclass
class SideResult:
    status: str
    observations: list[dict[str, Any]] = field(default_factory=list)
    reason: str | None = None


def strip_comments(text: str) -> str:
    """Strip trailing ``# ... #`` comments outside quotes."""
    quote = None
    escaped = False
    for index, char in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ("'", '"'):
            quote = char
        elif char == "#":
            return text[:index].rstrip()
    return text.strip()


def split_top_level(text: str) -> list[str]:
    """Split comma-separated arguments outside parentheses and quotes."""
    if not text.strip():
        return []
    parts: list[str] = []
    start = 0
    depth = 0
    quote = None
    escaped = False
    for index, char in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ("'", '"'):
            quote = char
        elif char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
            if depth < 0:
                raise ValueError("unbalanced argument delimiters")
        elif char == "," and depth == 0:
            parts.append(text[start:index].strip())
            start = index + 1
    if quote is not None or depth != 0:
        raise ValueError("unbalanced argument delimiters")
    tail = text[start:].strip()
    if tail:
        parts.append(tail)
    return parts


def split_top_level_colon(text: str) -> tuple[str, str]:
    """Split a call header from its argument list at the top-level colon."""
    depth = 0
    quote = None
    escaped = False
    for index, char in enumerate(text):
        if quote is not None:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ("'", '"'):
            quote = char
        elif char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
        elif char == ":" and depth == 0:
            return text[:index], text[index + 1 :]
    return text, ""


def parse_string_literal(token: str) -> bytes:
    if len(token) < 2 or token[0] not in ("'", '"') or token[-1] != token[0]:
        raise ValueError(f"invalid string literal: {token}")
    inner = token[1:-1]
    # Solidity test fixtures use C/Python-style escapes for byte strings.
    try:
        value = _ast.literal_eval(token)
        if not isinstance(value, str):
            raise ValueError
        return value.encode("utf-8")
    except SyntaxError, ValueError:
        # Fall back to latin-1 escapes for arbitrary byte fixtures.
        return inner.encode("latin1").decode("unicode_escape").encode("latin1")


def word_from_int(value: int) -> bytes:
    return (value % UINT256_MOD).to_bytes(32, "big")


def word_from_bytes(token: bytes, *, left: bool) -> bytes:
    if len(token) > 32:
        raise ValueError("word exceeds 32 bytes")
    padding = b"\x00" * (32 - len(token))
    return token + padding if left else padding + token


def encode_word_token(token: str) -> bytes | None:
    """Encode one semantic-test argument token.

    Returns raw bytes for string/hex chunks, and a 32-byte ABI word for numeric
    and alignment-wrapped tokens.
    """
    token = token.strip()
    if not token:
        raise ValueError("empty argument")
    if token.startswith("left(") and token.endswith(")"):
        inner = token[5:-1].strip()
        return encode_aligned(inner, left=True)
    if token.startswith("right(") and token.endswith(")"):
        inner = token[6:-1].strip()
        return encode_aligned(inner, left=False)
    if token.startswith('hex"') and token.endswith('"'):
        raw = token[4:-1]
        if len(raw) % 2:
            raise ValueError("odd-length hex literal")
        return bytes.fromhex(raw)
    if token[0] in ("'", '"'):
        return parse_string_literal(token)
    if token in ("true", "false"):
        return word_from_int(1 if token == "true" else 0)
    try:
        value = int(token, 0)
    except ValueError as error:
        raise ValueError(f"unsupported argument token: {token}") from error
    return word_from_int(value)


def encode_aligned(token: str, *, left: bool) -> bytes:
    if token.startswith('hex"') and token.endswith('"'):
        raw = token[4:-1]
        if len(raw) % 2:
            raise ValueError("odd-length hex literal")
        return word_from_bytes(bytes.fromhex(raw), left=left)
    if token[0] in ("'", '"'):
        return word_from_bytes(parse_string_literal(token), left=left)
    if token.startswith(("0x", "0X")):
        raw = token[2:]
        if not raw:
            raise ValueError("empty hex alignment token")
        if len(raw) % 2:
            raw = "0" + raw
        try:
            return word_from_bytes(bytes.fromhex(raw), left=left)
        except ValueError as error:
            raise ValueError(f"unsupported aligned argument: {token}") from error
    try:
        value = int(token, 0)
    except ValueError as error:
        raise ValueError(f"unsupported aligned argument: {token}") from error
    return word_from_int(value)


def encode_arguments(text: str) -> bytes:
    return b"".join(
        encoded
        for token in split_top_level(text)
        if (encoded := encode_word_token(token)) is not None
    )


def selector_for(signature: str, cast: str = DEFAULT_CAST) -> bytes:
    executable = shutil.which(cast) or cast
    result = subprocess.run(
        [executable, "sig", signature],
        check=True,
        text=True,
        capture_output=True,
        timeout=30,
    )
    value = result.stdout.strip()
    if not value.startswith("0x") or len(value) != 10:
        raise ValueError(f"cast sig returned unexpected selector: {value!r}")
    return bytes.fromhex(value[2:])


def parse_action(
    text: str,
    *,
    cast: str = DEFAULT_CAST,
    selector: Any = selector_for,
) -> Action:
    text = strip_comments(text).strip()
    if text.endswith(":"):
        text = text[:-1].rstrip()
    lhs, arg_text = split_top_level_colon(text)
    lhs = lhs.strip()
    arg_bytes = encode_arguments(arg_text) if arg_text.strip() else b""
    value = 0
    match = VALUE_SUFFIX.match(lhs)
    if match:
        lhs = match.group(1).strip()
        amount = int(match.group(2))
        value = amount * ETHER if match.group(3) == "ether" else amount
    if lhs == "balance":
        return Action("balance", "balance", b"", 0)
    if lhs == "storageEmpty":
        return Action("storage_empty", "storageEmpty", b"", 0)
    if lhs.startswith("isoltest_"):
        raise Unsupported(f"isoltest builtin `{lhs}` is not supported")
    if lhs == "()":
        return Action("fallback", "()", arg_bytes, value)
    match = SIGNATURE.match(lhs)
    if not match:
        raise Unsupported(f"call syntax `{lhs}` is not supported")
    name, raw_types = match.groups()
    types = re.sub(r"\s+", "", raw_types)
    signature = f"{name}({types})"
    if name == "constructor":
        return Action("constructor", signature, arg_bytes, value)
    if name in ("fallback", "receive"):
        return Action("fallback", "()", arg_bytes, value)
    return Action("call", signature, selector(signature, cast) + arg_bytes, value)


def _complete(text: str) -> bool:
    depth = 0
    quote = None
    escaped = False
    for char in text:
        if quote is not None:
            if escaped:
                escaped = False
            elif char == "\\":
                escaped = True
            elif char == quote:
                quote = None
            continue
        if char in ("'", '"'):
            quote = char
        elif char in "([":
            depth += 1
        elif char in ")]":
            depth -= 1
        elif char in ":" and depth == 0:
            # A trailing colon starts an argument list on the next line.
            pass
    if quote is not None or depth != 0:
        return False
    stripped = text.rstrip()
    return not stripped.endswith((",", ":"))


def parse_actions(
    expectations: str,
    *,
    cast: str = DEFAULT_CAST,
    selector: Any = selector_for,
) -> list[Action]:
    actions: list[Action] = []
    buffer = ""
    skipping_result = False

    def commit(value: str) -> None:
        nonlocal buffer
        value = value.strip()
        buffer = ""
        if not value:
            return
        actions.append(parse_action(value, cast=cast, selector=selector))

    for raw in expectations.splitlines():
        line = raw.strip()
        if not line:
            continue
        content = line[2:].strip() if line.startswith("//") else line
        if not content:
            continue
        if line.startswith("//"):
            content = strip_comments(content)
        if not content or content.startswith("#"):
            continue
        if content.startswith(("gas ", "~")):
            continue
        if content.startswith("->"):
            if buffer:
                commit(buffer)
            skipping_result = True
            continue
        if content.startswith("library:"):
            raise Unsupported("library deployment directives are not supported")
        if CALL_START.match(content):
            if buffer:
                commit(buffer)
            # Results may be on the same line.
            lhs, separator, _ = content.partition("->")
            if separator:
                commit(lhs)
                skipping_result = True
                continue
            buffer = content
            skipping_result = False
            if _complete(buffer):
                commit(buffer)
            continue
        if skipping_result:
            continue
        if buffer:
            buffer = f"{buffer} {content}"
            lhs, separator, _ = buffer.partition("->")
            if separator:
                commit(lhs)
                skipping_result = True
            elif _complete(buffer):
                commit(buffer)
    if buffer:
        commit(buffer)
    return actions


def _compile(
    command: str, sources: dict[str, str], settings: dict[str, Any], timeout: float
) -> dict[str, Any]:
    settings = dict(settings)
    settings["outputSelection"] = {
        "*": {
            "*": [
                "evm.bytecode.object",
                "evm.bytecode.linkReferences",
                "evm.deployedBytecode.object",
            ]
        }
    }
    request = {
        "language": "Solidity",
        "sources": {name: {"content": content} for name, content in sources.items()},
        "settings": settings,
    }
    argv = shlex.split(command)
    if not argv:
        raise ValueError("empty compiler command")
    try:
        process = subprocess.run(
            argv,
            input=json.dumps(request),
            text=True,
            capture_output=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return {"error": "timeout", "diagnostics": []}
    try:
        output = json.loads(process.stdout)
    except json.JSONDecodeError:
        return {
            "error": f"invalid standard JSON output (exit {process.returncode}): {process.stderr[-400:]}",
            "diagnostics": [],
        }
    try:
        items = diagnostics(output)
    except ValueError as error:
        return {"error": f"malformed diagnostics: {error}", "diagnostics": []}
    errors = [item for item in items if item["severity"] == "error"]
    if process.returncode != 0 and not errors:
        return {
            "error": f"compiler exited {process.returncode}: {process.stderr[-400:]}",
            "diagnostics": items,
        }
    return {
        "error": None if not errors else "compile error",
        "diagnostics": items,
        "output": output,
    }


def _select_contract(sources: dict[str, str], explicit: str | None) -> tuple[str, str]:
    if explicit:
        if ":" in explicit:
            source, _, name = explicit.partition(":")
            if source not in sources:
                raise Unsupported(f"contract source `{source}` not found")
            return source, name
        for source, content in sources.items():
            if re.search(rf"\bcontract\s+{re.escape(explicit)}\b", content):
                return source, explicit
        raise Unsupported(f"contract `{explicit}` not found in sources")
    candidates: list[tuple[str, str]] = []
    for source, content in sources.items():
        for match in CONTRACT_DECL.finditer(content):
            candidates.append((source, match.group(1)))
    if not candidates:
        raise Unsupported("no concrete contract declaration found")
    return candidates[-1]


def _artifact(output: dict[str, Any], source: str, contract: str) -> dict[str, Any]:
    contracts = output.get("contracts", {})
    group = contracts.get(source, {})
    if contract not in group:
        raise ValueError(f"contract `{source}:{contract}` missing from compiler output")
    evm_data = group[contract].get("evm", {})
    bytecode = evm_data.get("bytecode", {}).get("object")
    if not isinstance(bytecode, str):
        raise ValueError("missing bytecode object")
    link_references = evm_data.get("bytecode", {}).get("linkReferences", {})
    if link_references:
        raise Unsupported("constructor bytecode has link references")
    try:
        return {"bytecode": bytes.fromhex(bytecode.removeprefix("0x"))}
    except ValueError as error:
        raise ValueError("invalid bytecode hex") from error


def _snapshot(url: str, timeout: float) -> Any:
    response = rpc(url, "evm_snapshot", [], timeout)
    if "result" not in response:
        raise RuntimeError(f"evm_snapshot failed: {response.get('error')}")
    return response["result"]


def _revert(url: str, snapshot: Any, timeout: float) -> None:
    response = rpc(url, "evm_revert", [snapshot], timeout)
    if response.get("result") is not True:
        raise RuntimeError(f"evm_revert failed: {response.get('error')}")


def _deploy(
    url: str,
    sender: str,
    bytecode: bytes,
    args: bytes,
    value: int,
    timeout: float,
) -> dict[str, Any]:
    tx: dict[str, Any] = {
        "from": sender,
        "data": "0x" + (bytecode + args).hex(),
        "gas": TX_GAS,
    }
    if value:
        tx["value"] = hex(value)
    response = rpc(url, "eth_sendTransaction", [tx], timeout)
    if "result" not in response:
        return {
            "status": "rejected",
            "data": revert_data(response.get("error")),
        }
    receipt = wait_for_receipt(url, response["result"], timeout)
    if not receipt:
        return {"status": "no-receipt"}
    if receipt.get("status") != "0x1":
        return {
            "status": "revert",
            "logs": [normalize_log(log) for log in receipt.get("logs", [])],
        }
    address = receipt.get("contractAddress")
    if not isinstance(address, str):
        return {"status": "no-address"}
    address = address.lower()
    return {
        "status": "ok",
        "address": address,
        "logs": [normalize_log(log) for log in receipt.get("logs", [])],
        "storage": _storage_hash(url, address, timeout),
        "balance": _balance(url, address, timeout),
    }


def _balance(url: str, address: str, timeout: float) -> str:
    response = rpc(url, "eth_getBalance", [address, "latest"], timeout)
    if "result" not in response:
        raise RuntimeError(f"eth_getBalance failed: {response.get('error')}")
    return str(response["result"]).lower()


def _storage_hash(url: str, address: str, timeout: float) -> str:
    response = rpc(url, "eth_getProof", [address, [], "latest"], timeout)
    if "error" in response:
        raise RuntimeError(f"eth_getProof failed: {response['error']}")
    proof = response.get("result")
    if isinstance(proof, dict) and isinstance(proof.get("storageHash"), str):
        return proof["storageHash"].lower()
    raise RuntimeError("eth_getProof did not return storageHash")


def _observe(
    url: str,
    sender: str,
    bytecode: bytes,
    actions: list[Action],
    timeout: float,
) -> SideResult:
    snapshot = _snapshot(url, timeout)
    try:
        observations: list[dict[str, Any]] = []
        address: str | None = None
        deployed = False
        for index, action in enumerate(actions):
            if action.kind == "constructor":
                if deployed:
                    raise Unsupported("constructor action after deployment")
                outcome = _deploy(
                    url, sender, bytecode, action.calldata, action.value, timeout
                )
                deployed = True
                if outcome.get("status") == "ok":
                    address = outcome.pop("address")
                observations.append({"index": index, "kind": "constructor", **outcome})
                continue
            if not deployed:
                outcome = _deploy(url, sender, bytecode, b"", 0, timeout)
                deployed = True
                if outcome.get("status") == "ok":
                    address = outcome.pop("address")
                observations.append({"index": index, "kind": "deploy", **outcome})
            if address is None:
                observations.append(
                    {"index": index, "kind": action.kind, "status": "no-contract"}
                )
                continue
            if action.kind == "balance":
                observations.append(
                    {
                        "index": index,
                        "kind": "balance",
                        "balance": _balance(url, address, timeout),
                        "storage": _storage_hash(url, address, timeout),
                    }
                )
                continue
            if action.kind == "storage_empty":
                observations.append(
                    {
                        "index": index,
                        "kind": "storage_empty",
                        "storage": _storage_hash(url, address, timeout),
                        "balance": _balance(url, address, timeout),
                    }
                )
                continue
            envelope = {"from": sender, "gas": TX_GAS}
            if action.value:
                envelope["value"] = hex(action.value)
            call = eth_call(
                url, address, "0x" + action.calldata.hex(), timeout, envelope
            )
            tx = send_tx(
                url,
                sender,
                address,
                "0x" + action.calldata.hex(),
                timeout,
                value=action.value,
            )
            observations.append(
                {
                    "index": index,
                    "kind": "call",
                    "signature": action.signature,
                    "call": call,
                    "tx": tx,
                    "balance": _balance(url, address, timeout),
                }
            )
        return SideResult("ok", observations)
    finally:
        _revert(url, snapshot, timeout)


def _run_path(
    path: pathlib.Path,
    root: pathlib.Path,
    *,
    solc: str,
    solar: str,
    cast: str,
    rpc_url: str,
    timeout: float,
    contract: str | None,
) -> dict[str, Any]:
    key = path.relative_to(root).as_posix() if path.is_relative_to(root) else str(path)
    result: dict[str, Any] = {
        "path": key,
        "status": "skipped",
        "reason": None,
        "actions": [],
        "variants": [],
        "differences": [],
    }
    try:
        try:
            sources_data, metadata = suite.fixture(path, root, "solc")
            sources = {name: value["content"] for name, value in sources_data.items()}
            variants = suite.settings_variants(metadata, {})
            actions = parse_actions(metadata["expectations"], cast=cast)
        except (ValueError, UnicodeError) as error:
            raise Unsupported(str(error)) from error
        if not actions:
            raise Unsupported("no semantic call actions found")
        source_name, contract_name = _select_contract(sources, contract)
        result["contract"] = f"{source_name}:{contract_name}"
        result["actions"] = [
            {
                "kind": action.kind,
                "signature": action.signature,
                "value": action.value,
                "calldata": "0x" + action.calldata.hex(),
            }
            for action in actions
        ]
        for variant_index, settings in enumerate(variants):
            compile_results = {
                label: _compile(command, sources, settings, timeout)
                for label, command in (("solc", solc), ("solar", solar))
            }
            variant: dict[str, Any] = {
                "variant": variant_index,
                "settings": settings,
                "status": "skipped",
            }
            if any(item["error"] for item in compile_results.values()):
                errors_only = {
                    label: item["error"] for label, item in compile_results.items()
                }
                if all(item["error"] for item in compile_results.values()):
                    variant.update(
                        status="skipped",
                        reason="both compilers failed to compile",
                        errors=errors_only,
                        diagnostics={
                            label: item["diagnostics"]
                            for label, item in compile_results.items()
                        },
                    )
                else:
                    variant.update(
                        status="mismatch",
                        reason="compiler acceptance differs",
                        errors=errors_only,
                        diagnostics={
                            label: item["diagnostics"]
                            for label, item in compile_results.items()
                        },
                    )
                result["variants"].append(variant)
                continue
            try:
                artifacts = {
                    label: _artifact(item["output"], source_name, contract_name)
                    for label, item in compile_results.items()
                }
            except Unsupported as error:
                variant.update(status="skipped", reason=str(error))
                result["variants"].append(variant)
                continue
            except ValueError as error:
                variant.update(status="error", reason=str(error))
                result["variants"].append(variant)
                continue
            sides: dict[str, SideResult] = {}
            for label in ("solc", "solar"):
                try:
                    sides[label] = _observe(
                        rpc_url,
                        ANVIL_SENDER,
                        artifacts[label]["bytecode"],
                        actions,
                        timeout,
                    )
                except Unsupported as error:
                    sides[label] = SideResult("unsupported", reason=str(error))
                except Exception as error:
                    sides[label] = SideResult(
                        "error", reason=f"{type(error).__name__}: {error}"
                    )
            if sides["solc"].status != "ok" or sides["solar"].status != "ok":
                if any(side.status == "unsupported" for side in sides.values()):
                    variant.update(
                        status="skipped",
                        reason=next(
                            side.reason or "unsupported action"
                            for side in sides.values()
                            if side.status == "unsupported"
                        ),
                    )
                else:
                    variant.update(
                        status="error",
                        reason="execution infrastructure error",
                        sides={
                            label: {"status": side.status, "reason": side.reason}
                            for label, side in sides.items()
                        },
                    )
                result["variants"].append(variant)
                continue
            if sides["solc"].observations != sides["solar"].observations:
                differences = []
                paired = zip(
                    sides["solc"].observations,
                    sides["solar"].observations,
                    strict=True,
                )
                for left, right in paired:
                    if left != right:
                        differences.append(
                            {
                                "index": left.get("index"),
                                "kind": left.get("kind"),
                                "signature": left.get("signature"),
                                "solc": left,
                                "solar": right,
                            }
                        )
                variant.update(
                    status="mismatch",
                    reason="runtime observations differ",
                    differences=differences,
                    observations=sides["solar"].observations,
                )
                result["differences"].extend(differences)
            else:
                variant.update(
                    status="passed", observations=sides["solar"].observations
                )
            result["variants"].append(variant)
    except Unsupported as error:
        result.update(status="skipped", reason=str(error))
        return result
    except (ValueError, OSError, UnicodeError) as error:
        result.update(status="error", reason=str(error))
        return result
    statuses = [variant["status"] for variant in result["variants"]]
    if "mismatch" in statuses:
        result["status"] = "mismatch"
    elif "error" in statuses:
        result["status"] = "error"
    elif statuses and all(status == "skipped" for status in statuses):
        result["status"] = "skipped"
        result["reason"] = result["variants"][0].get("reason")
    elif statuses:
        result["status"] = "passed"
    return result


def run(
    paths: list[pathlib.Path],
    *,
    solc: str,
    solar: str,
    cast: str = DEFAULT_CAST,
    rpc_url: str = DEFAULT_RPC_URL,
    timeout: float = DEFAULT_TIMEOUT,
    contract: str | None = None,
    filter_text: str | None = None,
    max_tests: int | None = None,
    root: pathlib.Path | None = None,
) -> dict[str, Any]:
    files: list[tuple[pathlib.Path, pathlib.Path]] = []
    for raw in paths:
        path = raw.expanduser().resolve()
        if not path.exists():
            raise ValueError(f"semantic test path does not exist: {path}")
        if path.is_dir():
            origin = root.expanduser().resolve() if root else path
            found = sorted(path.rglob("*.sol"))
            files.extend((item, origin) for item in found)
        else:
            origin = root.expanduser().resolve() if root else path.parent
            files.append((path, origin))
    if filter_text:
        files = [item for item in files if filter_text in item[0].as_posix()]
    if max_tests is not None:
        files = files[:max_tests]
    if not files:
        raise ValueError("no semantic test files selected")
    results = [
        _run_path(
            path,
            origin,
            solc=solc,
            solar=solar,
            cast=cast,
            rpc_url=rpc_url,
            timeout=timeout,
            contract=contract,
        )
        for path, origin in files
    ]
    summary = {
        status: sum(item["status"] == status for item in results)
        for status in ("passed", "mismatch", "skipped", "error")
    }
    report = {
        "schema": SCHEMA,
        "summary": summary,
        "tests": results,
        "status": "mismatch" if summary["mismatch"] or summary["error"] else "passed",
    }
    return report


def print_summary(report: dict[str, Any]) -> None:
    summary = report["summary"]
    print(
        f"semantic: {summary['passed']} passed, {summary['mismatch']} mismatched, "
        f"{summary['error']} errors, {summary['skipped']} skipped",
        file=sys.stderr,
    )
    for item in report["tests"]:
        if item["status"] == "passed":
            continue
        reason = item.get("reason") or item["status"]
        print(f"[{item['status'].upper()}] {item['path']}: {reason}", file=sys.stderr)
        for difference in item["differences"][:5]:
            print(
                f"  action {difference['index']} {difference['kind']} "
                f"{difference['signature'] or ''}",
                file=sys.stderr,
            )
            print(
                f"    solc:  {json.dumps(difference['solc'], sort_keys=True)}",
                file=sys.stderr,
            )
            print(
                f"    solar: {json.dumps(difference['solar'], sort_keys=True)}",
                file=sys.stderr,
            )


class Tests(unittest.TestCase):
    def test_strip_comments_and_split(self):
        self.assertEqual(strip_comments("1, 2 # note"), "1, 2")
        self.assertEqual(
            split_top_level('a, (b, c), "d,e"'),
            ["a", "(b, c)", '"d,e"'],
        )

    def test_encode_arguments(self):
        self.assertEqual(
            encode_arguments('1, -1, left(0x2300ef), hex"AB33", "x"'),
            word_from_int(1)
            + word_from_int(-1)
            + word_from_bytes(bytes.fromhex("2300ef"), left=True)
            + bytes.fromhex("AB33")
            + b"x",
        )

    def test_parse_multiline_and_value(self):
        text = """
// constructor(), 2 wei: 3 ->
// gas irOptimized: 10
// f(uint256,uint256,uint256,uint256,uint256):
// 1,
// 1,
// 1,
// 1,
// 1
// -> 5
// balance -> 2
// storageEmpty -> 1
"""

        def fake_selector(signature, cast):
            return bytes.fromhex("12345678")

        actions = parse_actions(text, selector=fake_selector)
        self.assertEqual(
            [a.kind for a in actions],
            ["constructor", "call", "balance", "storage_empty"],
        )
        self.assertEqual(actions[0].value, 2)
        self.assertEqual(
            actions[1].calldata, bytes.fromhex("12345678") + word_from_int(1) * 5
        )
