//@ codegen-matrix: standard
//@ run-call: spend 1, 2, 3 => 7
//@ run-call: spend 1, 3, 4 => 3
//@ run-call: sum 1, 2, 3 => 34

// Reusing the outer hash must not mix up the inner keys of one mapping.
contract SlotHashReuse {
    mapping(uint256 => mapping(uint256 => uint256)) balances;

    constructor() {
        balances[1][2] = 10;
        balances[1][3] = 7;
    }

    function spend(uint256 id, uint256 from, uint256 value) external returns (uint256) {
        uint256 x = balances[id][from];
        unchecked {
            balances[id][from] = x - value;
        }
        return balances[id][from];
    }

    function sum(uint256 id, uint256 x, uint256 y) external view returns (uint256) {
        return balances[id][x] + balances[id][y] + balances[id][x] + balances[id][y];
    }
}
