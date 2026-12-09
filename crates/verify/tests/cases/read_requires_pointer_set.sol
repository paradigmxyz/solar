// Calling a function pointer that a hooked variable holds reads the variable, so the hook's
// condition is an obligation there. bad_direct verified when the call skipped the read.
pragma solidity ^0.8.20;

contract HookFunctionPointer {
    /// @custom:read-requires false
    function() internal pure returns (uint256) internal stored;

    function one() internal pure returns (uint256) {
        return 1;
    }

    // expect: read-requires does not hold at this read
    /// @custom:ensures result == 1
    function bad_direct() external returns (uint256 result) {
        stored = one;
        result = stored();
    }

    // expect: read-requires does not hold at this read
    /// @custom:ensures result == 1
    function bad_copied() external returns (uint256 result) {
        stored = one;
        function() internal pure returns (uint256) f = stored;
        result = f();
    }
}
