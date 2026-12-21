// A pure function whose assembly sets a reference's address, then reads through it, returns
// what memory holds there: no function of its arguments. Its calls are not linked as equal.
pragma solidity ^0.8.0;

contract ForgeReference {
    function ptr() internal pure returns (uint256) {
        bytes memory a;
        assembly {
            a := 64
        }
        return a.length;
    }

    /// @custom:ensures result
    function bad_same_pointer() public pure returns (bool result) {
        assembly {
            mstore(64, 128)
        }
        uint256 first = ptr();
        assembly {
            mstore(64, 192)
        }
        return first == ptr();
    }
}
