// SPDX-License-Identifier: MIT
pragma solidity ^0.8.28;

/// Library functions a caller summarizes by their specs: their raw writes and ETH transfers act
/// in the caller's context.
library LS {
    function set(bytes32 s, uint256 v) internal { assembly { tstore(s, v) } }
    /// @custom:ensures true
    function clear(bytes32 s) internal { assembly { tstore(s, 0) } }
    /// @custom:ensures true
    function rawSet(uint256 s) internal { assembly { sstore(s, 7) } }
    /// @custom:ensures true
    function pay(address payable a, uint256 v) internal { a.transfer(v); }
}

/// A contract calling a summarized library function: the library's raw writes reach the
/// contract's own storage, at slots never checked against its layout.
contract LSHost {
    uint256 transient t;
    uint256 x;

    /// The library's tstore(0, 0) lands on t (slot 0 of transient storage). False.
    /// @custom:ensures r == 5
    function bad_hostTransientVar() external returns (uint256 r) {
        t = 5;
        LS.clear(bytes32(0));
        r = t;
    }

    /// The library overwrites raw transient slot 1. False.
    /// @custom:ensures r == 5
    function bad_hostTraw() external returns (uint256 r) {
        assembly { tstore(1, 5) }
        LS.clear(bytes32(uint256(1)));
        assembly { r := tload(1) }
    }

    /// The library's raw sstore may land on x. False.
    /// @custom:ensures x == 5
    function bad_hostRawStorage() external {
        x = 5;
        LS.rawSet(0);
    }

    /// The transfer's recipient may reenter and write t. False.
    /// @custom:ensures r == 5
    function bad_hostTransferT() external returns (uint256 r) {
        t = 5;
        LS.pay(payable(address(0x1234)), 0);
        r = t;
    }

    /// The library's transfer moves this contract's ETH. False.
    /// @custom:ensures address(this).balance == old(address(this).balance)
    function bad_hostBalance() external {
        LS.pay(payable(address(0x1234)), 1);
    }

    /// Storage keeps its value across a summarized call that writes only transient storage.
    /// @custom:ensures x == 5
    function ok_hostStorageKept() external {
        x = 5;
        LS.clear(bytes32(uint256(1)));
    }

    /// Inlined library code acts on this contract's transient storage.
    /// @custom:ensures r == 9
    function ok_hostInlined() external returns (uint256 r) {
        LS.set(bytes32(uint256(3)), 9);
        assembly { r := tload(3) }
    }
}
