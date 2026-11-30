#!/usr/bin/env bash
# Control for `frontend`: solar's standard JSON with the first uint256 type string of its AST
# rewritten to uint128, as a front end that typed one expression differently would print it.
# The frontend check must report the mismatch. Usage: SOLAR=... solar_ast_retype.sh --standard-json
set -euo pipefail
"${SOLAR:?set SOLAR to the solar binary}" "$@" | python3 -I -c '
import json, sys
out = json.load(sys.stdin)
done = False
def walk(v):
    global done
    if done:
        return
    if isinstance(v, dict):
        td = v.get("typeDescriptions")
        if isinstance(td, dict) and td.get("typeString") == "uint256" and v.get("nodeType") == "Identifier":
            td["typeString"] = "uint128"
            td["typeIdentifier"] = "t_uint128"
            done = True
            return
        for x in v.values():
            walk(x)
    elif isinstance(v, list):
        for x in v:
            walk(x)
walk(out.get("sources", {}))
json.dump(out, sys.stdout)
'
