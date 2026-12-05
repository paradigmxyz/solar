// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A revealed body equals the opaque application only where it lies in the return type's range,
// so a lemma cannot become vacuous by revealing an out-of-range value.
library RevealRange {
    /// @custom:opaque
    function inc(uint256 a) internal pure returns (uint256) {
        return a + 1;
    }

    /// @custom:opaque
    function uinc(uint256 a) internal pure returns (uint256) {
        unchecked {
            return a + 1;
        }
    }

    // inc(2^256 - 1) is a uint256, never 2^256
    /// @custom:broadcast
    /// @custom:ensures inc(a) == a + 1
    function bad_incDef(uint256 a) internal pure {
        /// @custom:reveal inc(a)
        return;
    }

    /// @custom:broadcast
    /// @custom:requires a < 2 ** 256 - 1
    /// @custom:ensures inc(a) == a + 1
    function ok_incDef(uint256 a) internal pure {
        /// @custom:reveal inc(a)
        return;
    }

    // expect: whose body is not a spec body
    function bad_reveal_unchecked(uint256 a) internal pure {
        /// @custom:reveal uinc(a)
        return;
    }
}

contract RevealUser {
    /// @custom:broadcast-use RevealRange.bad_incDef
    /// @custom:ensures a < 2 ** 256 - 1
    function bad_vacuous(uint256 a) public pure {
        /// @custom:assert RevealRange.inc(a) >= 0
        return;
    }

    /// @custom:broadcast-use RevealRange.ok_incDef
    /// @custom:ensures RevealRange.inc(a) == a + 1
    function ok_use(uint256 a) public pure {
        require(a < 100);
    }
}
