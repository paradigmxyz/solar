// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

library StorageSlot {
    struct AddressSlot {
        address value;
    }

    function getAddressSlot(bytes32 slot) internal pure returns (AddressSlot storage r) {
        assembly {
            r.slot := slot
        }
    }
}

library ImplLib {
    // keccak256("erc1967.proxy.implementation") - 1
    bytes32 internal constant IMPL_SLOT =
        0x360894a13ba1a3210667c828492db98dca3e2076cc3735a920a3ca505d382bbc;

    function getImpl() internal view returns (address) {
        return StorageSlot.getAddressSlot(IMPL_SLOT).value;
    }

    function setImpl(address impl) internal {
        StorageSlot.getAddressSlot(IMPL_SLOT).value = impl;
    }
}

contract Erc7201Test {
    struct Market {
        mapping(address => uint256) balances;
        uint256 total;
    }

    struct EngineStorage {
        mapping(uint256 => Market) markets;
    }

    struct ConfigStorage {
        mapping(uint256 => uint256) caps;
        mapping(address => bool) flags;
    }

    struct InitStorage {
        uint64 initialized;
    }

    // keccak256(abi.encode(uint256(keccak256("test.engine")) - 1)) & ~bytes32(uint256(0xff))
    bytes32 private constant ENGINE_SLOT =
        0x1111111111111111111111111111111111111111111111111111111111111100;
    bytes32 private constant CONFIG_SLOT =
        0x2222222222222222222222222222222222222222222222222222222222222200;
    bytes32 private constant INIT_SLOT =
        0x3333333333333333333333333333333333333333333333333333333333333300;

    function _getEngine() private pure returns (EngineStorage storage $) {
        assembly {
            $.slot := ENGINE_SLOT
        }
    }

    function _getConfig() private pure returns (ConfigStorage storage $) {
        assembly {
            $.slot := CONFIG_SLOT
        }
    }

    function _initSlot() internal pure returns (bytes32) {
        return INIT_SLOT;
    }

    function _getInit() private pure returns (InitStorage storage $) {
        bytes32 slot = _initSlot();
        assembly {
            $.slot := slot
        }
    }

    function _market(uint256 id) private pure returns (Market storage) {
        return _getEngine().markets[id];
    }

    function balanceOf(uint256 id, address user) public view returns (uint256) {
        return _market(id).balances[user];
    }

    function getCap(uint256 id) public view returns (uint256) {
        ConfigStorage storage $ = _getConfig();
        return $.caps[id];
    }

    /// @custom:requires _getEngine().markets[id].balances[user] + amt <= type(uint256).max
    /// @custom:requires _getEngine().markets[id].total + amt <= type(uint256).max
    /// @custom:ensures balanceOf(id, user) == old(balanceOf(id, user)) + amt
    /// @custom:ensures _getEngine().markets[id].total == old(_getEngine().markets[id].total) + amt
    /// @custom:ensures getCap(id) == old(getCap(id))
    /// @custom:ensures forall uint256 j, address u :: (j != id || u != user) ==> balanceOf(j, u) == old(balanceOf(j, u))
    function ok_deposit_and_frame(uint256 id, address user, uint256 amt) external {
        Market storage m = _market(id);
        m.balances[user] += amt;
        m.total += amt;
    }

    /// @custom:ensures _getConfig().flags[user] == allowed
    /// @custom:ensures _getEngine().markets[id].total == old(_getEngine().markets[id].total)
    function ok_direct_call_lhs(address user, bool allowed, uint256 id) external {
        _getConfig().flags[user] = allowed;
    }

    /// @custom:ensures _getInit().initialized == version
    /// @custom:ensures _getConfig().caps[0] == old(_getConfig().caps[0])
    function ok_indirect_slot_helper(uint64 version) external {
        InitStorage storage $ = _getInit();
        $.initialized = version;
    }

    /// @custom:ensures ImplLib.getImpl() == impl
    /// @custom:ensures _getConfig().caps[0] == old(_getConfig().caps[0])
    function ok_library_storage_slot(address impl) external {
        ImplLib.setImpl(impl);
    }

    /// @custom:requires n <= 10
    /// @custom:ensures getCap(0) == old(getCap(0))
    function ok_loop_frame_disjoint_namespace(uint256 n) external {
        uint256 i = 0;
        /// @custom:invariant i <= n
        while (i < n) {
            _getEngine().markets[i].total = i;
            i += 1;
        }
    }

    /// @custom:ensures balanceOf(id, user) == old(balanceOf(id, user))
    function bad_wrong_post(uint256 id, address user) external {
        _market(id).balances[user] = 1;
    }

    // expect: unsupported
    function bad_dynamic_slot(bytes32 s) external returns (uint64) {
        InitStorage storage $;
        assembly {
            $.slot := s
        }
        return $.initialized;
    }

    // expect: unsupported
    function bad_low_slot() external returns (uint64) {
        InitStorage storage $;
        assembly {
            $.slot := 1
        }
        return $.initialized;
    }

    // expect: raw storage
    function bad_raw_sstore_collision() external {
        assembly {
            sstore(CONFIG_SLOT, 1)
        }
    }

    function _copyMarket(Market storage a, Market storage b) private {
        a.total = b.total;
    }

    // expect: may name the same storage
    function bad_aliased_storage_args(uint256 id1, uint256 id2) external {
        _copyMarket(_market(id1), _market(id2));
    }
}
