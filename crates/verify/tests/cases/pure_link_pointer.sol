// A pure function whose assembly reads a reference's address returns a value no argument fixes:
// each call allocates anew. Its calls are not linked as equal.
pragma solidity ^0.8.0;

contract PointerAlloc {
    function ptr() internal pure returns (uint256 r) {
        bytes memory a = bytes("ok");
        assembly {
            r := a
        }
        return r;
    }

    /// @custom:ensures result
    function bad_same_pointer() public pure returns (bool result) {
        uint256 first = ptr();
        return first == ptr();
    }
}
