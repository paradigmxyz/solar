// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

import {ScopedLibB} from "./auxiliary/ScopedLibB.sol";

library Errors {
    error MainFileError();
}

library ScopedLibA {
    struct Slot {
        address value;
    }

    struct Set {
        uint256 a;
    }

    function setVal(Set storage self, uint256 v) internal {
        self.a = v;
    }
}

contract ScopedTypes {
    using ScopedLibA for ScopedLibA.Set;
    using ScopedLibB for ScopedLibB.Set;

    ScopedLibA.Set private setA;
    ScopedLibB.Set private setB;

    /// Colliding nested struct vs UDVT (`ScopedLibA.Slot` vs `ScopedLibB.Slot`) and
    /// colliding nested structs (`ScopedLibA.Set` vs `ScopedLibB.Set`) resolve cleanly.
    /// @custom:ensures rawOut == raw
    /// @custom:ensures setA.a == va && setB.b == vb
    function ok_scoped_types(bytes32 raw, uint256 va, uint256 vb) external returns (bytes32 rawOut) {
        ScopedLibB.Slot s = ScopedLibB.Slot.wrap(raw);
        rawOut = ScopedLibB.fromSlot(s);
        ScopedLibA.Slot memory aSlot = ScopedLibA.Slot({value: address(this)});
        require(aSlot.value == address(this), Errors.MainFileError());
        setA.setVal(va);
        setB.setVal(vb);
    }
}
