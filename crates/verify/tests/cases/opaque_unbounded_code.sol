// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Code may not call a `@custom:unbounded` spec function however the call resolves: attached by
// a using-for (a library or a function list) or inherited and called by its bare name.
library S {
    /// @custom:opaque
    /// @custom:unbounded
    function next(uint256 n) internal pure returns (uint256) {
        return n + 1;
    }
}

contract UsingLibrary {
    using S for uint256;

    // expect: code may not call it
    function bad_using(uint256 n) external pure returns (uint256) {
        return n.next();
    }
}

contract UsingList {
    using {S.next} for uint256;

    // expect: code may not call it
    function bad_using_list(uint256 n) external pure returns (uint256) {
        return n.next();
    }
}

contract Base {
    /// @custom:opaque
    /// @custom:unbounded
    function inc(uint256 n) internal pure returns (uint256) {
        return n + 1;
    }
}

contract Derived is Base {
    // expect: code may not call it
    function bad_inherited(uint256 n) external pure returns (uint256) {
        return inc(n);
    }
}
