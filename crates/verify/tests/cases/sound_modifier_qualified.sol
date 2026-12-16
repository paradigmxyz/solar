pragma solidity ^0.8.20;

contract QualifiedBase {
    uint256 seen;

    modifier gate(uint256 left, uint256 right) virtual {
        require(left == 1 && right == 2);
        seen = 12;
        _;
    }
}

contract QualifiedDerived is QualifiedBase {
    // Same types, renamed parameters: an unqualified call dispatches here, while a qualified
    // `QualifiedBase.gate` invocation runs the base declaration.
    modifier gate(uint256 right, uint256 left) override {
        require(right == 10 && left == 20);
        seen = 30;
        _;
    }

    /// @custom:ensures seen == 12
    function ok_qualified_positional(uint256 a, uint256 b)
        external
        QualifiedBase.gate(a, b)
    {}

    /// @custom:ensures seen == 12
    function ok_qualified_named(uint256 a, uint256 b)
        external
        QualifiedBase.gate({right: b, left: a})
    {}

    /// @custom:ensures seen == 30
    function ok_unqualified(uint256 a, uint256 b)
        external
        gate({right: b, left: a})
    {}
}
