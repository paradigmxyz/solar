// A @custom:unbounded spec function is for specs only: an external call of it is refused too.
pragma solidity ^0.8.0;

contract S {
    /// @custom:opaque
    /// @custom:unbounded
    function next(uint256 n) external pure returns (uint256) {
        return n + 1;
    }
}

contract C {
    function bad_external(S s, uint256 n) external pure returns (uint256) {
        return s.next(n);
    }
}
