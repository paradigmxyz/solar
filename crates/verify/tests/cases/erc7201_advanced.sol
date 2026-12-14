// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

library LibStore {
    struct Entry {
        uint256 val;
    }

    struct LibState {
        mapping(uint256 => Entry) entries;
        mapping(uint256 => uint256) other;
    }

    bytes32 private constant SLOT =
        0x1111111111111111111111111111111111111111111111111111111111111100;

    function get() internal pure returns (LibState storage $) {
        assembly {
            $.slot := SLOT
        }
    }

    function getEntry(uint256 id) internal view returns (Entry storage) {
        return get().entries[id];
    }

    function setEntry(uint256 id, uint256 v) internal {
        getEntry(id).val = v;
    }
}

library LibForward {
    function writeThrough(uint256 id, uint256 v) internal {
        LibStore.setEntry(id, v);
    }
}

abstract contract Base {
    uint256 public baseVal;

    function bump(uint256 x) public virtual {
        baseVal += x;
    }
}

contract Erc7201Advanced is Base {
    struct Market {
        uint256 principal;
    }

    struct Cluster {
        uint256 weight;
    }

    struct EngineState {
        mapping(uint256 => Market) markets;
        mapping(uint256 => Cluster) clusters;
    }

    bytes32 private constant ENGINE_SLOT =
        0x2222222222222222222222222222222222222222222222222222222222222200;

    function _state() private pure returns (EngineState storage $) {
        assembly {
            $.slot := ENGINE_SLOT
        }
    }

    function _readMarket(Market storage m, uint256 cid) internal view returns (uint256) {
        return m.principal + _state().clusters[cid].weight;
    }

    function _updateClusterFromMarket(Market storage m, uint256 cid) internal {
        _state().clusters[cid].weight += m.principal;
    }

    function _touchMarketDirect(Market storage m, uint256 id) internal {
        m.principal += 1;
        _state().markets[id].principal += 1;
    }

    function _sinkBytes(bytes memory data) internal pure returns (uint256) {
        return data.length;
    }

    /// Transitive library ERC-7201 slot write and storage-return helper.
    /// @custom:ensures LibStore.get().entries[id].val == v
    function ok_transitive_lib_erc7201(uint256 id, uint256 v) external {
        LibForward.writeThrough(id, v);
    }

    /// Explicit base-contract call (`Base.bump(...)`).
    /// @custom:ensures baseVal == old(baseVal) + x
    function ok_explicit_base_call(uint256 x) external {
        Base.bump(x);
    }

    /// Disjoint fields in an ERC-7201 struct (`markets` vs `clusters`) do not falsely alias.
    /// @custom:ensures _state().clusters[cid].weight == old(_state().clusters[cid].weight) + _state().markets[mid].principal
    function ok_disjoint_erc7201_fields(uint256 mid, uint256 cid) external {
        Market storage m = _state().markets[mid];
        _updateClusterFromMarket(m, cid);
    }

    /// View helper receiving a storage reference does not trigger aliasing error.
    /// @custom:ensures r == _state().markets[mid].principal + _state().clusters[cid].weight
    function ok_view_storage_arg(uint256 mid, uint256 cid) external view returns (uint256 r) {
        Market storage m = _state().markets[mid];
        r = _readMarket(m, cid);
    }

    /// Same-field ERC-7201 aliasing must still be rejected.
    // expect: reaches storage it also gets as a storage argument
    function bad_same_erc7201_field_alias(uint256 mid) external {
        Market storage m = _state().markets[mid];
        _touchMarketDirect(m, mid);
    }

    /// Fresh `abi.encode*` and string literals do not alias caller memory.
    /// @custom:ensures a >= 0 && b >= 0
    function ok_fresh_memory_args(uint256 x) external pure returns (uint256 a, uint256 b) {
        a = _sinkBytes(abi.encode(x));
        b = _sinkBytes("hello");
    }
}
