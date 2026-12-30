"""Shared validation for standard-JSON compiler outputs and saved attempts."""

import json

STORAGE_LAYOUTS = ("storageLayout", "transientStorageLayout")


def contract_outputs(output, require_contracts=True):
    if not isinstance(output, dict):
        raise ValueError("standard JSON output is not an object")
    errors = output.get("errors", [])
    if not isinstance(errors, list) or any(not isinstance(e, dict) for e in errors):
        raise ValueError("malformed standard JSON errors")
    failures = [e for e in errors if e.get("severity") == "error"]
    if failures:
        messages = [
            str(e.get("formattedMessage") or e.get("message") or e)
            for e in failures[:3]
        ]
        detail = "\n".join(messages)
        if len(failures) > 3:
            detail += f"\n... {len(failures) - 3} more errors in stdout.txt"
        raise ValueError("compiler error diagnostics:\n" + detail)
    contracts = output.get("contracts", {})
    # Sources without contracts, such as only free enums, still have an AST.
    if not isinstance(contracts, dict) or not (
        contracts or (not require_contracts and output.get("sources"))
    ):
        raise ValueError("missing contract outputs")
    return contracts


def diagnostics(output):
    """Normalized compiler diagnostics, in a stable order.

    Compares severity, code, message and source spans while ignoring
    presentation-only fields such as formatted text and order.
    """
    if not isinstance(output, dict):
        raise ValueError("standard JSON output is not an object")
    errors = output.get("errors", [])
    if not isinstance(errors, list) or any(not isinstance(e, dict) for e in errors):
        raise ValueError("malformed standard JSON errors")
    normalized = []
    for error in errors:
        severity = error.get("severity")
        message = error.get("message")
        code = error.get("errorCode")
        if not isinstance(severity, str) or not severity:
            raise ValueError("diagnostic severity must be a nonempty string")
        if not isinstance(message, str):
            raise ValueError("diagnostic message must be a string")
        if code is not None and not isinstance(code, str):
            raise ValueError("diagnostic errorCode must be a string")

        def location(value):
            if value is None:
                return None
            if not isinstance(value, dict):
                raise ValueError("diagnostic source location must be an object")
            file = value.get("file")
            start = value.get("start")
            end = value.get("end")
            if type(start) is not int or type(end) is not int:
                raise ValueError("malformed diagnostic source location")
            if start == -1 and end == -1:
                return None
            if not isinstance(file, str) or start < 0 or end < start:
                raise ValueError("malformed diagnostic source location")
            return {"file": file, "start": start, "end": end}

        secondary = error.get("secondarySourceLocations", [])
        if not isinstance(secondary, list):
            raise ValueError("diagnostic secondary source locations must be a list")
        item = {
            "severity": severity.lower(),
            "errorCode": code,
            "message": " ".join(message.split()),
            "sourceLocation": location(error.get("sourceLocation")),
        }
        secondary_locations = [location(value) for value in secondary]
        if secondary_locations:
            item["secondarySourceLocations"] = sorted(
                secondary_locations,
                key=lambda value: json.dumps(value, sort_keys=True),
            )
        normalized.append(item)
    normalized.sort(key=lambda item: json.dumps(item, sort_keys=True))
    return normalized


def read_attempt(directory, allow_errors=False):
    result = json.loads((directory / "result.json").read_text(encoding="utf-8"))
    if (
        not isinstance(result, dict)
        or result.get("error")
        or result.get("failure")
        or result.get("returncode") != 0
    ):
        raise ValueError(f"failed compiler attempt: {directory}")
    request = json.loads((directory / "input.json").read_text(encoding="utf-8"))
    output = json.loads((directory / "stdout.txt").read_text(encoding="utf-8"))
    if not isinstance(request, dict):
        raise ValueError("standard JSON input is not an object")
    if allow_errors:
        diagnostics(output)
    else:
        contract_outputs(output, require_contracts=False)
    return request, output
