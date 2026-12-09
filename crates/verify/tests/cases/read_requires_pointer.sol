// Calling a function pointer that a hooked variable holds, or taking its selector, reads the
// variable: the hook's condition is an obligation there. Each bad_* verified when the call and
// the selector skipped the read.
pragma solidity ^0.8.0;

contract C {
    /// @custom:read-requires false
    function() internal view returns (uint256) stored;

    /// @custom:read-requires false
    function() external view returns (uint256) ext;

    function bad_call() external view returns (uint256) {
        return stored();
    }

    // expect: read-requires does not hold at this read
    function bad_selector() external view returns (bytes4) {
        return ext.selector;
    }

    function bad_copy() external view returns (uint256) {
        function() internal view returns (uint256) f = stored;
        return f();
    }
}
