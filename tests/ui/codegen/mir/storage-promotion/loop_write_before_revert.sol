//@ codegen-matrix: standard
//@ run-call: test => 0
//@ run-call: testDiv => 0
//@ run-call: testBeforeStore => 36
// SPDX-License-Identifier: MIT
pragma solidity ^0.8.26;
contract C {
    uint256 public observed;
    uint256 x;
    error Lost(uint256 iteration);

    // Storage promotion keeps the first write of the loop in storage, so a `staticcall` still
    // traps there with empty returndata before the loop reaches `Lost(2)`.
    function touch(uint256 n) external {
        for (uint256 i; i < n; ++i) {
            x = i ^ 1;
            if (i == 2) revert Lost(i);
        }
    }

    function test() external returns (uint256) {
        (bool ok, bytes memory reason) = address(this).staticcall(abi.encodeCall(this.touch, (4)));
        observed = ok ? 1 : reason.length;
        return observed;
    }

    // The same holds when the revert comes from a failed check inside the loop body.
    function touchDiv(uint256 n) external {
        for (uint256 i; i < n; ++i) {
            x += 1;
            if (i == 2) x = x / (n - 4);
        }
    }

    function testDiv() external returns (uint256) {
        (bool ok, bytes memory reason) = address(this).staticcall(abi.encodeCall(this.touchDiv, (4)));
        observed = ok ? 1 : reason.length;
        return observed;
    }

    // A revert before any write never runs an `SSTORE`, so the caller still sees the error.
    function touchBeforeStore(uint256 n) external {
        for (uint256 i; i < n; ++i) {
            if (i == 0) revert Lost(i);
            x = i ^ 1;
        }
    }

    function testBeforeStore() external returns (uint256) {
        (bool ok, bytes memory reason) =
            address(this).staticcall(abi.encodeCall(this.touchBeforeStore, (4)));
        observed = ok ? 1 : reason.length;
        return observed;
    }
}
