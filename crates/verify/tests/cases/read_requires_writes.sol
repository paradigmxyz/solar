// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Writes are no reads at any depth: assigning or deleting a field of an element, a field of a
// field or an element of a field's array owes nothing, even under a hook that no read meets.
// Index values in a write's target are still reads.
contract ReadHookWrites {
    struct Inner {
        uint256 x;
        uint256[] xs;
    }

    struct S {
        uint256 x;
        Inner inner;
        uint256[] arr;
    }

    /// @custom:read-requires false
    mapping(uint256 => S) internal m;

    function ok_write(uint256 k) public {
        m[k].x = 1;
    }

    function ok_erase(uint256 k) public {
        delete m[k].x;
    }

    function ok_write_nested(uint256 k) public {
        m[k].inner.x = 1;
    }

    function ok_erase_nested(uint256 k) public {
        delete m[k].inner.x;
    }

    function ok_erase_inner(uint256 k) public {
        delete m[k].inner;
    }

    function ok_erase_elem(uint256 k, uint256 i) public {
        delete m[k].arr[i];
    }

    function ok_write_nested_elem(uint256 k, uint256 i) public {
        m[k].inner.xs[i] = 1;
    }

    function ok_erase_nested_elem(uint256 k, uint256 i) public {
        delete m[k].inner.xs[i];
    }

    function ok_pointer(uint256 k) public {
        S storage s = m[k];
        s.inner.x = 1;
        delete s.inner.x;
    }

    function ok_tuple(uint256 k) public {
        (m[k].inner.x, m[k].x) = (1, 2);
    }

    // expect: read-requires does not hold at this read
    function bad_compound_nested(uint256 k) public {
        m[k].inner.x += 1;
    }

    // expect: read-requires does not hold at this read
    function bad_read_nested(uint256 k) public view returns (uint256) {
        return m[k].inner.x;
    }

    // expect: read-requires does not hold at this read
    function bad_index_reads(uint256 k) public {
        m[m[k].x].inner.x = 1;
    }

    // expect: read-requires does not hold at this read
    function bad_delete_index_reads(uint256 k) public {
        delete m[m[k].x].inner.x;
    }
}
