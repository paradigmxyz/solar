// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

library Errors {
    error OtherFileError();
}

library ScopedLibB {
    type Slot is bytes32;

    struct Set {
        uint256 b;
    }

    function toSlot(bytes32 raw) internal pure returns (Slot) {
        return Slot.wrap(raw);
    }

    function fromSlot(Slot s) internal pure returns (bytes32) {
        return Slot.unwrap(s);
    }

    function setVal(Set storage self, uint256 v) internal {
        self.b = v;
    }
}
