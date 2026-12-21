// A selector of a function a field holds reads the field's variable, and its hook. bad_selector
// verified with no obligation when `guarded.ptr` was taken for a function's name.
pragma solidity ^0.8.20;

contract SelectorStruct {
    struct S {
        function() external returns (uint256) ptr;
    }

    /// @custom:read-requires false
    S internal guarded;

    // expect: read-requires does not hold at this read
    function bad_selector() external view returns (bytes4) {
        return guarded.ptr.selector;
    }

    // expect: read-requires does not hold at this read
    function bad_copy() external view returns (function() external returns (uint256)) {
        return guarded.ptr;
    }
}
