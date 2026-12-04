pragma solidity ^0.8.20;
// Where the memory models meet: a memory local that copies a reference (memalias::must_alias)
// with array lengths in struct fields (vc/structlen.rs) and with bytes (vc/bytes.rs). A bytes
// local that copies a reference is not renamed, so a write through it stays refused.
contract LanesMeet {
    struct S {
        uint256[] a;
        uint256 n;
    }

    /// The length of a struct's array field survives a write through the second name.
    /// @custom:ensures r == 8
    function ok_alias_struct_len(uint256 k) external pure returns (uint256 r) {
        S memory s = S(new uint256[](3), k);
        S memory t = s;
        t.n = 5;
        r = s.a.length + s.n;
    }

    /// The write through t is not lost: s.n is 5, not k.
    /// @custom:ensures r == 3 + k
    function bad_alias_struct_len(uint256 k) external pure returns (uint256 r) {
        S memory s = S(new uint256[](3), k);
        S memory t = s;
        t.n = 5;
        r = s.a.length + s.n;
    }

    /// The array behind the second name is the first's: a push-free element write shows.
    /// @custom:ensures r == 1
    function ok_alias_struct_elem() external pure returns (uint256 r) {
        S memory s = S(new uint256[](3), 0);
        S memory t = s;
        t.a[2] = 1;
        r = s.a[2];
    }

    /// @custom:ensures r == 0
    function bad_alias_struct_elem() external pure returns (uint256 r) {
        S memory s = S(new uint256[](3), 0);
        S memory t = s;
        t.a[2] = 1;
        r = s.a[2];
    }

    // b[0] is 0x01, written through c; refused, never proved.
    // expect: aliases `b` and `c` is written
    /// @custom:ensures r == 0x02
    function bad_alias_bytes(bytes memory b) external pure returns (bytes1 r) {
        require(b.length > 0);
        bytes memory c = b;
        c[0] = 0x01;
        r = b[0];
    }
}
