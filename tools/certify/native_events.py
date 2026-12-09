#!/usr/bin/env python3
"""Certify the pinned Events Solidity example on macOS and cross-check its runtime."""

from native_runtime import main

if __name__ == "__main__":
    main(default_contract="Events")
