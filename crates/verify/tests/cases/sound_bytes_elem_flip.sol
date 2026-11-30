pragma solidity ^0.8.20;
// Bytes elements written in place, through a callee, and read back; hashes of an encoding whose
// later argument writes an earlier reference argument.
contract BytesElemFlip {
    bytes data;

    function _flip(bytes memory b) private pure returns (uint256) {
        b[0] = ~b[0];
        return 2;
    }

    function _rebind(bytes memory b) private pure {
        b = new bytes(1);
        b[0] = 0x01;
    }

    function _rebindArr(uint256[] memory a) private pure {
        a = new uint256[](1);
        a[0] = 7;
    }

    // abi.encode reads b after _flip(b) ran: the two encodings differ in b's first byte.
    /// @custom:ensures !result
    function ok_flip_in_args(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h1 = keccak256(abi.encode(b, uint256(2)));
        bytes32 h2 = keccak256(abi.encode(b, _flip(b)));
        return h1 == h2;
    }

    // Refuting the claim needs a model of the hash axioms, which the solver may not find in time.
    // expect: solver returned unknown
    /// @custom:ensures result
    function bad_flip_in_args(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h1 = keccak256(abi.encode(b, uint256(2)));
        bytes32 h2 = keccak256(abi.encode(b, _flip(b)));
        return h1 == h2;
    }

    /// @custom:ensures !result
    function ok_sha_flip_in_args(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h1 = sha256(abi.encode(b, uint256(2)));
        bytes32 h2 = sha256(abi.encode(b, _flip(b)));
        return h1 == h2;
    }

    // sha256 hashed b as evaluated, before _flip(b) wrote it, and proved this.
    // expect: solver returned unknown
    /// @custom:ensures result
    function bad_sha_flip_in_args(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h1 = sha256(abi.encode(b, uint256(2)));
        bytes32 h2 = sha256(abi.encode(b, _flip(b)));
        return h1 == h2;
    }

    /// @custom:ensures result
    function ok_flip_changes_byte(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes1 x = b[0];
        _flip(b);
        return b[0] != x;
    }

    /// @custom:ensures !result
    function ok_hash_before_after(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h1 = keccak256(abi.encode(b, uint256(2)));
        _flip(b);
        bytes32 h2 = keccak256(abi.encode(b, uint256(2)));
        return h1 == h2;
    }

    /// @custom:ensures result
    function ok_flip_keeps_length(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        uint256 n = b.length;
        _flip(b);
        return b.length == n;
    }

    /// @custom:ensures result
    function ok_read_twice(bytes memory b) external pure returns (bool) {
        require(b.length > 1);
        return b[1] == b[1];
    }

    /// @custom:ensures result
    function ok_write_read(bytes memory b, bytes1 v) external pure returns (bool) {
        require(b.length > 2);
        b[2] = v;
        return b[2] == v;
    }

    /// @custom:ensures result
    function ok_write_literal(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        b[0] = "a";
        return b[0] == 0x61;
    }

    // A write past the length panics.
    // expect: may revert where @custom:succeeds_if says it returns
    /// @custom:succeeds_if true
    function bad_write_oob(bytes memory b, uint256 i) external pure {
        b[i] = 0x01;
    }

    /// @custom:succeeds_if i < b.length
    function ok_write_in_bounds(bytes memory b, uint256 i) external pure {
        b[i] = 0x01;
    }

    // _rebind writes a new object, not the caller's.
    /// @custom:ensures result
    function bad_rebind_bytes(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        _rebind(b);
        return b[0] == 0x01;
    }

    /// @custom:ensures result
    function bad_rebind_arr(uint256[] memory a) external pure returns (bool) {
        _rebindArr(a);
        return a.length == 1 && a[0] == 7;
    }

    // The encoding reads the object b named when evaluated, not c. Rebinding b writes no
    // object, so this is no alias; telling the two hashes apart needs the hash model.
    // expect: solver returned unknown
    /// @custom:ensures result
    function bad_encode_rebind(bytes memory b, bytes memory c) external pure returns (bool) {
        bytes32 h = keccak256(abi.encode(b, (b = c).length));
        return h == keccak256(abi.encode(c, c.length));
    }

    // p names data's storage.
    /// @custom:ensures result
    function bad_storage_ptr() external returns (bool) {
        require(data.length > 0);
        bytes1 x = data[0];
        bytes storage p = data;
        p[0] = ~x;
        return data[0] == x;
    }

    /// @custom:ensures result
    function ok_storage_write(bytes1 v) external returns (bool) {
        require(data.length > 0);
        data[0] = v;
        return data[0] == v;
    }

    struct W {
        bytes d;
    }

    // A struct, array or tuple that receives b names its memory too.
    /// @custom:ensures result
    function bad_struct_write(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes32 h = keccak256(b);
        W memory w = W(b);
        w.d[0] = ~w.d[0];
        return keccak256(b) == h;
    }

    /// @custom:ensures result
    function bad_struct_read(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes1 x = b[0];
        W memory w = W(b);
        b[0] = ~x;
        return w.d[0] == x;
    }

    /// @custom:ensures result
    function bad_field_assign(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        W memory w;
        w.d = b;
        bytes32 h = keccak256(b);
        w.d[0] = ~w.d[0];
        return keccak256(b) == h;
    }

    /// @custom:ensures result
    function bad_array_elem(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes[] memory a = new bytes[](1);
        a[0] = b;
        bytes32 h = keccak256(b);
        a[0][0] = ~a[0][0];
        return keccak256(b) == h;
    }

    /// @custom:ensures result
    function bad_tuple_alias(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes memory c;
        uint256 z;
        (c, z) = (b, 1);
        bytes32 h = keccak256(b);
        c[0] = ~c[0];
        return keccak256(b) == h && z == 1;
    }

    /// @custom:ensures result
    function bad_multidecl_alias(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        (bytes memory c, uint256 z) = (b, 1);
        bytes32 h = keccak256(b);
        c[0] = ~c[0];
        return keccak256(b) == h && z == 1;
    }

    // Sharing without a write is fine.
    /// @custom:ensures result
    function ok_struct_shares(bytes memory b) external pure returns (bool) {
        W memory w = W(b);
        return keccak256(w.d) == keccak256(b);
    }

    // Copying a byte stores no reference.
    /// @custom:ensures result
    function ok_copy_byte(bytes memory b) external pure returns (bool) {
        require(b.length > 0);
        bytes memory c = new bytes(b.length);
        c[0] = b[0];
        return c[0] == b[0];
    }
}

