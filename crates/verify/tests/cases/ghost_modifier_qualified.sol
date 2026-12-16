pragma solidity ^0.8.20;

/// @custom:ghost uint256 total
contract GhostQualifiedBase {
    uint256 stored;

    modifier gate() virtual {
        _;
        /// @custom:ghost total = total + 1
        stored += 1;
    }
}

contract GhostQualifiedDerived is GhostQualifiedBase {
    modifier gate() override {
        _;
    }

    /// The qualified invocation runs the base modifier, whose ghost update the transition
    /// export must account for.
    /// @custom:ensures stored == old(stored) + 3
    function use_qualified() external GhostQualifiedBase.gate {
        /// @custom:ghost total = total + 2
        stored += 2;
    }
}

/// @custom:ghost uint256 total
contract GhostCleanBase {
    uint256 stored;

    modifier gate() virtual {
        _;
    }
}

contract GhostCleanDerived is GhostCleanBase {
    modifier gate() override {
        _;
        /// @custom:ghost total = total + 1
        stored += 1;
    }

    /// The qualified invocation does not run this contract's ghost-updating override.
    /// @custom:ensures stored == old(stored) + 2
    function use_qualified_clean() external GhostCleanBase.gate {
        /// @custom:ghost total = total + 2
        stored += 2;
    }
}
