// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A reveal names the declaration the call resolves to, through an import alias too: the checks
// on what may be revealed apply to that declaration.
import {Rec as R} from "./auxiliary/reveal_alias/Rec.sol";

contract RevealAlias {
    // expect: needs a `@custom:decreases` measure
    function bad_alias_recursive(uint256 n) public pure {
        /// @custom:reveal R.bad(n)
        /// @custom:assert 1 == 2
        n;
    }

    /// @custom:ensures result == R.sum(1)
    function ok_alias_measured() public pure returns (uint256 result) {
        /// @custom:reveal R.sum(1)
        /// @custom:reveal R.sum(0)
        result = 1;
    }
}
