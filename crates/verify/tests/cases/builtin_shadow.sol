// Solidity lets code shadow a global (`keccak256`, `abi`, `msg`, ..). A use of a shadowed name
// may mean the declaration, so it never gets the global's meaning: it runs as the code it names, or
// is not supported. Each bad_* fails or is refused.
pragma solidity ^0.8.0;

interface I {
    function encodePacked(uint256 v) external returns (bytes memory);
}

contract Hashes {
    uint256 x;

    function keccak256(bytes memory) internal returns (bytes32) {
        x = 1;
        return bytes32(0);
    }

    function sha256(bytes memory) internal returns (bytes32) {
        x = 2;
        return bytes32(0);
    }

    function addmod(uint256, uint256, uint256) internal pure returns (uint256) {
        return 0;
    }

    function mulmod(uint256, uint256, uint256) internal pure returns (uint256) {
        return 0;
    }

    function require(bool) internal pure {}

    /// A `@custom:check` is enforced by the instrumented revert, not the shadowed require.
    /// @custom:check x < 1000
    /// @custom:ensures result < 1000
    function ok_check_shadowed(uint256 x) public pure returns (uint256) {
        return x;
    }

    function bad_keccak_writes(bytes memory a) public {
        x = 0;
        keccak256(a);
        assert(x == 0);
    }

    function bad_keccak_injective(bytes memory a, bytes memory b) public {
        require(a.length != b.length);
        assert(keccak256(a) != keccak256(b));
    }

    function bad_sha256_writes(bytes memory a) public {
        x = 0;
        sha256(a);
        assert(x == 0);
    }

    function bad_addmod() public pure {
        assert(addmod(1, 1, 3) == 2);
    }

    function bad_mulmod() public pure {
        assert(mulmod(2, 3, 5) == 1);
    }

    function bad_require(uint256 a) public pure {
        require(a == 1);
        assert(a == 1);
    }
}

contract Params {
    struct M {
        address sender;
        uint256 timestamp;
        address origin;
    }

    function bad_abi_param(I abi) public {
        assert(abi.encodePacked(uint256(1)).length == 32);
    }

    function bad_msg_param(M memory msg) public pure {
        address a = msg.sender;
        msg.sender = address(uint160(a) + 1);
        assert(a == msg.sender);
    }

    function bad_block_param(M memory block) public pure {
        uint256 a = block.timestamp;
        block.timestamp = a + 1;
        assert(a == block.timestamp);
    }

    function bad_tx_param(M memory tx) public pure {
        address a = tx.origin;
        tx.origin = address(uint160(a) + 1);
        assert(a == tx.origin);
    }
}
