// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

struct Quote {
    address token;
    uint256 price;
}

struct Query {
    address base;
    bytes extra;
}

interface IFeed {
    function read(bytes32[] calldata keys) external view returns (bytes32[] memory);
    function read(bytes32 key) external view returns (bytes32);
    function getQuote(address asset) external view returns (Quote memory);
    function hashQuery(Query memory q) external view returns (bytes32);
    function isPaused() external view returns (bool);
}

interface IFlag {
    /// @custom:succeeds-if true
    function isPaused() external view returns (bool);
}

interface IMarker {
    function ping(uint256 x) external view returns (bool);
    function pong(address a, bytes calldata b) external;
}

interface ISingle {
    function supportsInterface(bytes4 id) external view returns (bool);
}

library CallLib {
    /// @custom:ensures __calls[target] == old(__calls[target]) + 1
    function touch(address target) internal {
        (bool ok,) = target.call("");
        require(ok);
    }
}

/// @custom:invariant OWNER != address(0)
contract InterfaceAndViews {
    address public immutable OWNER;
    IFlag public immutable CONFIG;

    constructor(address owner_, IFlag config_) {
        require(owner_ != address(0));
        OWNER = owner_;
        CONFIG = config_;
    }

    // 1. Overloaded interface resolution (`read(bytes32)` vs `read(bytes32[])`)
    /// @custom:ensures result == (feed.read(slot) != bytes32(0))
    function ok_overload(IFeed feed, bytes32 slot) external view returns (bool) {
        return feed.read(slot) != bytes32(0);
    }

    /// @custom:ensures result == (feed.read(slot) == bytes32(0))
    function bad_overload(IFeed feed, bytes32 slot) external view returns (bool) {
        return feed.read(slot) != bytes32(0);
    }

    // 2. Host immutable preserved across a summarized calling-out library function
    /// @custom:ensures OWNER == old(OWNER) && OWNER != address(0) && __calls[target] == old(__calls[target]) + 1
    function ok_immutable_preserved(address target) external {
        CallLib.touch(target);
    }

    /// @custom:ensures OWNER == address(0) && __calls[target] == old(__calls[target]) + 1
    function bad_immutable_wrong(address target) external {
        CallLib.touch(target);
    }

    // 3. Struct-returning and struct-taking deterministic views
    /// @custom:ensures result == feed.getQuote(asset).price
    function ok_struct_view_ret(IFeed feed, address asset) external view returns (uint256) {
        Quote memory q = feed.getQuote(asset);
        return q.price;
    }

    /// @custom:ensures result == feed.getQuote(asset).price + 1
    function bad_struct_view_ret(IFeed feed, address asset) external view returns (uint256) {
        Quote memory q = feed.getQuote(asset);
        return q.price;
    }

    /// @custom:ensures result == feed.hashQuery(q)
    function ok_struct_view_arg(IFeed feed, Query memory q) external view returns (bytes32) {
        return feed.hashQuery(q);
    }

    /// @custom:ensures result == bytes32(0)
    function bad_struct_view_arg(IFeed feed, Query memory q) external view returns (bytes32) {
        return feed.hashQuery(q);
    }

    // 4. Concrete `type(I).interfaceId`
    /// @custom:ensures result == (type(ISingle).interfaceId == bytes4(0x01ffc9a7))
    /// @custom:ensures type(ISingle).interfaceId == bytes4(0x01ffc9a7)
    /// @custom:ensures type(IMarker).interfaceId == (IMarker.ping.selector ^ IMarker.pong.selector)
    function ok_interface_id() external pure returns (bool) {
        return type(ISingle).interfaceId == ISingle.supportsInterface.selector;
    }

    /// @custom:ensures type(ISingle).interfaceId == bytes4(0xffffffff)
    function bad_interface_id() external pure returns (bool) {
        return true;
    }

    // 5. Unnamed tuple return access (`result0`, `result1`)
    /// @custom:ensures result0 == x + 1 && result1 == (x > 0)
    function ok_tuple_ret(uint256 x) external pure returns (uint256, bool) {
        require(x < type(uint256).max);
        return (x + 1, x > 0);
    }

    /// @custom:ensures result0 == x && result1 == (x > 0)
    function bad_tuple_ret(uint256 x) external pure returns (uint256, bool) {
        require(x < type(uint256).max);
        return (x + 1, x > 0);
    }

    // 6. Same-name external call does not trigger false recursion on succeeds-if
    /// @custom:succeeds-if msg.value == 0 && address(CONFIG) != address(0)
    /// @custom:ensures result == CONFIG.isPaused()
    function isPaused() public view returns (bool) {
        return CONFIG.isPaused();
    }

    /// @custom:succeeds-if msg.value == 0 && address(CONFIG) != address(0)
    /// @custom:ensures result == CONFIG.isPaused()
    function ok_same_name_ext_call() external view returns (bool) {
        return isPaused();
    }

    /// @custom:succeeds-if msg.value == 0 && address(CONFIG) != address(0)
    /// @custom:ensures result == !CONFIG.isPaused()
    function bad_same_name_ext_call() external view returns (bool) {
        return isPaused();
    }
}
