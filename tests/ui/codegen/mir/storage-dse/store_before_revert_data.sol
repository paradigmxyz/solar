//@ codegen-matrix: standard
//@ run-call: transient => 0
//@ run-call: persistent => 0

// A static call traps on `TSTORE`/`SSTORE` with empty returndata, so deleting
// the store lets `revert Lost(n)` run and changes the bytes the caller sees.
contract StoreBeforeRevertData {
    uint256 transient t;
    uint256 p;
    error Lost(uint256 iteration);

    function touchTransient(uint256 n) external {
        t = n;
        revert Lost(n);
    }

    function touchPersistent(uint256 n) external {
        p = n;
        revert Lost(n);
    }

    function transient() external view returns (uint256) {
        (bool ok, bytes memory reason) =
            address(this).staticcall(abi.encodeCall(this.touchTransient, (4)));
        return ok ? 1 : reason.length;
    }

    function persistent() external view returns (uint256) {
        (bool ok, bytes memory reason) =
            address(this).staticcall(abi.encodeCall(this.touchPersistent, (4)));
        return ok ? 1 : reason.length;
    }
}
