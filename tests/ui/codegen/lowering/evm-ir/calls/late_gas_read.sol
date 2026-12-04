//@ codegen-matrix: standard
//@ run-call: h; gas=120000 => true

// The gas operand of the second call is read before the first call, so the backend must not read
// it again at the second call. Read before the first call, it leaves the second call about 38000
// gas, enough for its fresh `SSTORE`; read after the first call, it leaves about 13000 and the
// store fails.

contract LateGasRead {
    function burn() external {
        assembly { sstore(1, 1) }
    }

    function store() external {
        assembly { sstore(2, 1) }
    }

    function h() external returns (bool ok) {
        uint256 g;
        unchecked { g = gasleft() - 60000; }
        (bool s,) = address(this).call{gas: 30000}(abi.encodeCall(this.burn, ()));
        s;
        (ok,) = address(this).call{gas: g}(abi.encodeCall(this.store, ()));
    }
}
