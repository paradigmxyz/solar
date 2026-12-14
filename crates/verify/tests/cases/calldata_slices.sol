// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

// A slice of `bytes` is a function of the bytes and its bounds, so code and specs name the same
// value; `bytesN(b)` keeps the leading bytes of `b`; and `msg.sig` is `bytes4(msg.data)`. Together
// they let a spec state what an access manager checks: `canCall(caller, this, bytes4(data[0:4]))`
// on `_msgData()`, as OpenZeppelin's `AccessManaged` does.
interface IAuthority {
    function canCall(address caller, address target, bytes4 selector) external view returns (bool);
}

abstract contract Context {
    function _msgSender() internal view virtual returns (address) {
        return msg.sender;
    }

    function _msgData() internal view virtual returns (bytes calldata) {
        return msg.data;
    }
}

abstract contract Managed is Context {
    IAuthority internal authority;

    modifier restricted() {
        _checkCanCall(_msgSender(), _msgData());
        _;
    }

    function _checkCanCall(address caller, bytes calldata data) internal view {
        require(authority.canCall(caller, address(this), bytes4(data[0:4])), "unauthorized");
    }
}

contract Slices is Managed {
    uint256 internal x;

    // --- the selector an authority is asked about

    /// @custom:ensures old(authority.canCall(msg.sender, address(this), msg.sig))
    function ok_sig() external {
        require(authority.canCall(msg.sender, address(this), msg.sig));
        x = 1;
    }

    /// @custom:ensures old(authority.canCall(msg.sender, address(this), bytes4(msg.data[0:4])))
    function ok_slice() external {
        require(authority.canCall(msg.sender, address(this), bytes4(msg.data[0:4])));
        x = 1;
    }

    /// @custom:ensures old(authority.canCall(msg.sender, address(this), msg.sig))
    function ok_slice_is_sig() external {
        require(authority.canCall(msg.sender, address(this), bytes4(msg.data[0:4])));
        x = 1;
    }

    /// @custom:ensures authority.canCall(msg.sender, address(this), bytes4(msg.data[0:4]))
    function ok_slice_stable() external view {
        require(authority.canCall(msg.sender, address(this), bytes4(msg.data[0:4])));
    }

    /// The modifier slices `_msgData()` in an internal function.
    /// @custom:ensures old(authority.canCall(msg.sender, address(this), msg.sig))
    /// @custom:ensures x == v
    function ok_restricted(uint256 v) external restricted {
        x = v;
    }

    /// @custom:ensures old(authority.canCall(msg.sender, address(this), bytes4(msg.data[:4])))
    function ok_restricted_slice(uint256 v) public restricted {
        x = v;
    }

    // expect: postcondition not satisfied
    /// @custom:ensures old(authority.canCall(msg.sender, address(this), msg.sig))
    function bad_unrestricted(uint256 v) external {
        x = v;
    }

    /// Another selector than the one checked.
    /// @custom:ensures old(authority.canCall(msg.sender, address(this), bytes4(0x12345678)))
    function bad_wrong_selector(uint256 v) external restricted {
        x = v;
    }

    /// Another slice than the one checked.
    /// @custom:ensures old(authority.canCall(msg.sender, address(this), bytes4(msg.data[4:8])))
    function bad_wrong_slice(uint256 v) external restricted {
        x = v;
    }

    /// Another caller than the one checked.
    /// @custom:ensures old(authority.canCall(tx.origin, address(this), msg.sig))
    function bad_wrong_caller(uint256 v) external restricted {
        x = v;
    }

    /// A function summarized by its contract names the same slice at the call.
    /// @custom:ensures data.length >= 4 && result == bytes4(data[0:4])
    function _selector(bytes calldata data) internal pure returns (bytes4) {
        return bytes4(data[0:4]);
    }

    function ok_summarized() external pure {
        assert(_selector(msg.data) == msg.sig);
    }

    // --- msg.sig is the first four bytes of the calldata

    function ok_bytes4_of_calldata() external pure {
        assert(bytes4(msg.data) == msg.sig);
    }

    function ok_longer_slice() external pure {
        assert(bytes4(msg.data[0:36]) == msg.sig);
    }

    function ok_whole_slice() external pure {
        bytes calldata all = msg.data[:];
        assert(bytes4(all) == msg.sig);
        assert(all.length == msg.data.length && keccak256(all) == keccak256(msg.data));
    }

    function ok_leading_bytes() external pure {
        assert(bytes2(msg.data[0:2]) == bytes2(msg.sig));
    }

    /// A slice shorter than the type is padded with zeros on the right.
    function ok_short_slice_padded() external pure {
        assert(bytes4(msg.data[0:2]) == bytes4(bytes2(msg.sig)));
    }

    function bad_short_slice_is_sig() external pure {
        assert(bytes4(msg.data[0:2]) == msg.sig);
    }

    function ok_empty_slice() external pure {
        assert(bytes4(msg.data[0:0]) == bytes4(0));
    }

    function bad_other_offset() external pure {
        assert(bytes4(msg.data[4:8]) == msg.sig);
    }

    /// Calldata shorter than four bytes (a `receive`, a `fallback`) has a zero-padded `msg.sig`.
    /// @custom:ensures msg.sig != bytes4(0)
    function bad_sig_not_zero() public {
        x = 1;
    }

    /// Bytes other than the calldata have nothing to do with `msg.sig`.
    function bad_parameter_is_sig(bytes calldata d) external pure {
        assert(bytes4(d[0:4]) == msg.sig);
    }

    // --- slices are functions of the bytes and the bounds

    function ok_same_slice(bytes calldata d) external pure {
        assert(bytes4(d[4:8]) == bytes4(d[4:8]));
        assert(keccak256(d[4:]) == keccak256(d[4:]));
    }

    function ok_same_word(bytes calldata d) external pure {
        assert(bytes4(d[4:8]) == bytes4(d[4:36]));
        assert(bytes32(d[4:36]) == bytes32(d[4:68]));
    }

    function bad_different_slices(bytes calldata d) external pure {
        assert(bytes4(d[0:4]) == bytes4(d[4:8]));
    }

    function bad_different_bytes(bytes calldata a, bytes calldata b) external pure {
        assert(bytes4(a[0:4]) == bytes4(b[0:4]));
    }

    function bad_different_starts(bytes calldata d) external pure {
        assert(keccak256(d[0:4]) == keccak256(d[1:5]));
    }

    function ok_length(bytes calldata d, uint256 a, uint256 b) external pure {
        bytes calldata s = d[1:3];
        assert(s.length == 2);
        s = d[a:b];
        assert(s.length == b - a);
        s = d[a:];
        assert(s.length == d.length - a);
    }

    function bad_length(bytes calldata d, uint256 a, uint256 b) external pure {
        bytes calldata s = d[a:b];
        assert(s.length == b);
    }

    // --- a slice past the end reverts in code, and a spec assumes nothing about its bounds

    function ok_reverts_when_short(bytes calldata d) external pure {
        d[4:8];
        assert(d.length >= 8);
    }

    /// @custom:succeeds-if msg.value == 0 && d.length >= 8
    function ok_succeeds(bytes calldata d) external pure returns (bytes4) {
        return bytes4(d[4:8]);
    }

    /// @custom:succeeds-if msg.value == 0
    function bad_succeeds(bytes calldata d) external pure returns (bytes4) {
        return bytes4(d[4:8]);
    }

    /// @custom:ensures bytes4(msg.data[0:4]) == msg.sig
    function ok_spec_slice() public {
        require(msg.data.length >= 4);
        x = 1;
    }

    /// Reached from a `fallback`, the calldata may be shorter than the slice.
    /// @custom:ensures bytes4(msg.data[0:4]) == msg.sig
    function bad_spec_slice_short() public {
        x = 1;
    }

    /// @custom:ensures d[0:100].length >= 0 && d.length >= 100
    function bad_spec_assumes_bounds(bytes calldata d) external {
        x = d.length;
    }

    /// @custom:ensures a[0:5].length >= 0 && a.length >= 5
    function bad_spec_assumes_array_bounds(uint256[] calldata a) external {
        x = a.length;
    }

    /// @custom:requires keccak256(d[0:100]) != bytes32(0)
    function bad_requires_assumes_bounds(bytes calldata d) external pure {
        assert(d.length >= 100);
    }

    /// What is known of slices contradicts nothing, whatever the bounds and the length.
    function bad_facts_consistent(bytes calldata d, uint256 a, uint256 b) external pure {
        bytes memory m = d[a:];
        require(bytes32(d[a:b]) == bytes32(m) && bytes32(d[:]) == bytes32(d[0:0]));
        require(bytes4(d[0:1]) != bytes4(d[1:33]) && bytes4(d[a:b][1:]) != bytes4(m));
        require(bytes4(msg.data[0:4]) == bytes4(msg.data[:]) && bytes4(msg.data[2:3]) == bytes4(msg.data[0:0]));
        assert(false);
    }

    // --- bytesN(b) is a prefix of b, not b itself

    function ok_bytes4_range(bytes calldata d) external pure {
        assert(uint32(bytes4(d)) <= type(uint32).max);
    }

    function ok_narrower_prefix(bytes memory m) external pure {
        assert(bytes4(bytes32(m)) == bytes4(m));
    }

    /// A copy of a slice to memory is the slice.
    function ok_copied_slice(bytes calldata d) external pure {
        bytes memory m = d[0:4];
        assert(m.length == 4 && bytes4(m) == bytes4(d));
    }

    function bad_prefix_is_bytes(bytes calldata a, bytes calldata b) external pure {
        require(bytes4(a) == bytes4(b));
        assert(keccak256(a) == keccak256(b));
    }

    function bad_prefix_is_length(bytes memory a, bytes memory b) external pure {
        require(bytes4(a) == bytes4(b));
        assert(a.length == b.length);
    }
}
