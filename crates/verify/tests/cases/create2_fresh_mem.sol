// SPDX-License-Identifier: MIT
pragma solidity ^0.8.24;

// Passing a fresh call result (e.g., `_buildCode(x)` or `bytes.concat(...)`) as a `bytes memory`
// argument to a helper whose assembly only reads it and assigns scalar variables (such as
// `addr := create2(...)`) does not write through the memory parameter and must not be rejected as
// a memory-aliasing error. Assembly that mutates memory (`mstore`) or reassigns a non-scalar
// Solidity variable still counts as writing through the parameter.

library DeployLib {
    function deploy(uint256 amount, bytes32 salt, bytes memory bytecode) internal returns (address addr) {
        require(bytecode.length != 0);
        assembly ("memory-safe") {
            addr := create2(amount, add(bytecode, 0x20), mload(bytecode), salt)
        }
        require(addr != address(0));
    }

    function readLen(bytes memory data) internal pure returns (uint256 len) {
        assembly ("memory-safe") {
            let tmp := mload(data)
            len := tmp
        }
    }

    function mutateMemory(bytes memory data) internal pure {
        assembly ("memory-safe") {
            mstore(0x00, mload(data))
        }
    }

    function aliasRef(bytes memory data) internal pure returns (uint256) {
        bytes memory other;
        assembly ("memory-safe") {
            other := data
        }
        return other.length;
    }
}

contract Create2FreshMem {
    mapping(address => bool) public deployed;

    function _buildCode(uint256 arg) internal pure returns (bytes memory) {
        return bytes.concat(hex"6000", abi.encode(arg));
    }

    /// @custom:ensures result != address(0)
    /// @custom:ensures deployed[result]
    function ok_deploy_from_helper_call(bytes32 salt, uint256 arg) external returns (address) {
        address a = DeployLib.deploy(0, salt, _buildCode(arg));
        deployed[a] = true;
        return a;
    }

    /// @custom:ensures result != address(0)
    function ok_deploy_from_bytes_concat(bytes32 salt, bytes memory suffix) external returns (address) {
        return DeployLib.deploy(0, salt, bytes.concat(hex"6000", suffix));
    }

    /// @custom:ensures true
    function ok_read_len_from_helper(uint256 arg) external pure returns (uint256) {
        return DeployLib.readLen(_buildCode(arg));
    }

    // expect: may alias a caller object the callee writes
    function bad_mutate_from_helper(uint256 arg) external pure {
        DeployLib.mutateMemory(_buildCode(arg));
    }

    // expect: may alias a caller object the callee writes
    function bad_alias_ref_from_helper(uint256 arg) external pure returns (uint256) {
        return DeployLib.aliasRef(_buildCode(arg));
    }
}
