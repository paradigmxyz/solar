pragma solidity ^0.8.20;
// The first read of the free memory pointer (0x40) in a block is some address past the scratch
// space with free memory behind it, but only while the block has not written that word itself:
// after a copy or a write over 0x40-0x5f its bytes may be forgotten (or dropped where branches
// disagree), and reading them again gives whatever was written there, not a free memory pointer.
contract AsmFmpClobber {
    /// @custom:ensures r == b.length
    function ok_fmp_read_first(bytes memory b) public pure returns (uint256 r) {
        assembly {
            let p := mload(0x40)
            mstore(p, 1)
        }
        r = b.length;
    }

    /// @custom:ensures r == b.length
    function ok_fmp_bump(bytes memory b) public pure returns (uint256 r) {
        assembly {
            let p := mload(0x40)
            mstore(0x40, add(p, 0x20))
            mstore(p, 1)
        }
        r = b.length;
    }

    // calldata chosen so that its bytes 0x40-0x5f are 0x80 makes p point at b's length word.
    // expect: is symbolic
    /// @custom:ensures r == l
    function bad_copy_over_fmp(bytes memory b) public view returns (uint256 r, uint256 l) {
        l = b.length;
        assembly {
            calldatacopy(0x00, 0x00, 0x60)
            let p := mload(0x40)
            mstore(p, 0)
        }
        r = b.length;
    }

    // With c set, p is 0x80: b's length word.
    // expect: is symbolic
    /// @custom:ensures r == l
    function bad_branch_fmp(bytes memory b, bool c) public pure returns (uint256 r, uint256 l) {
        l = b.length;
        assembly {
            if c {
                mstore(0x40, 0x80)
            }
            let p := mload(0x40)
            mstore(p, 0)
        }
        r = b.length;
    }
}
