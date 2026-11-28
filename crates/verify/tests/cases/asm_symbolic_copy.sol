pragma solidity ^0.8.20;
// A copy into memory whose location or length is symbolic (`returndatacopy`, `calldatacopy`,
// `codecopy`, a call's output buffer) is modelled where the solver shows it stays in the scratch
// words (0x00-0x3f) on its path: it clobbers those bytes only. Where it may go past it, it may
// overwrite Solidity's memory (the free memory pointer, the zero slot, objects the executor
// models as values), so nothing checked after it may rest on that memory, nor may a contract
// that callers rely on: such a function is not verified.
library Copy {
    // No contract: inlined at each call site, where the copy is judged.
    function raw(uint256 n) internal view {
        assembly {
            calldatacopy(0x00, 0x00, n)
        }
    }

    function scratch(uint256 n) internal view {
        if (n <= 0x40) {
            assembly {
                calldatacopy(0x00, 0x00, n)
            }
        }
    }
}

contract AsmSymbolicCopy {
    // Nothing is checked after the copy and callers rely on no contract of it: nothing rests on
    // the memory it wrote.
    function ok_unchecked(uint256 n) public view {
        assembly {
            calldatacopy(0x00, 0x00, n)
        }
    }

    function ok_unchecked_call(address t, uint256 off) public {
        assembly {
            pop(call(gas(), t, 0, 0x00, 0x00, off, 0x20))
        }
    }

    /// @custom:requires n <= 0x40
    /// @custom:ensures r == b.length
    function ok_bounded(bytes memory b, uint256 n) public view returns (uint256 r) {
        assembly {
            returndatacopy(0x00, 0x00, n)
        }
        r = b.length;
    }

    /// @custom:ensures r == b.length
    function ok_branch(bytes memory b, uint256 n) public view returns (uint256 r) {
        Copy.scratch(n);
        r = b.length;
    }

    /// @custom:requires off <= 0x20
    /// @custom:ensures r == b.length
    function ok_call_out_scratch(address t, bytes memory b, uint256 off) public returns (uint256 r) {
        assembly {
            pop(call(gas(), t, 0, 0x00, 0x00, off, 0x20))
        }
        r = b.length;
    }

    // An empty copy writes nothing, wherever it points.
    /// @custom:ensures r == b.length
    function ok_empty(bytes memory b, uint256 off) public view returns (uint256 r) {
        assembly {
            codecopy(off, 0x00, 0x00)
        }
        r = b.length;
    }

    // The copy clobbers the scratch word it lands in.
    // expect: postcondition not satisfied
    /// @custom:requires n > 0 && n <= 0x20
    /// @custom:ensures r == 7
    function bad_scratch_stale(uint256 n) public view returns (uint256 r) {
        assembly {
            mstore(0x00, 7)
            calldatacopy(0x00, 0x00, n)
            r := mload(0x00)
        }
    }

    // With off = b + 0x20 and a callee that returns 32 bytes, the call's output overwrites b[0]:
    // the memory-as-values model would prove r == s.
    // expect: which may overwrite Solidity memory: not supported where anything is checked after it
    /// @custom:ensures r == s
    function bad_call_out(address t, bytes memory b, uint256 off) public returns (bytes1 r, bytes1 s) {
        require(b.length > 0);
        s = b[0];
        assembly {
            pop(call(gas(), t, 0, 0x00, 0x00, off, 0x20))
        }
        r = b[0];
    }

    // Inlined: calldatacopy(0, 0, 0xa0) overwrites b's length word at 0x80.
    // expect: which may overwrite Solidity memory: not supported where anything is checked after it
    /// @custom:ensures r == l
    function bad_inlined(bytes memory b, uint256 n) public view returns (uint256 r, uint256 l) {
        l = b.length;
        Copy.raw(n);
        r = b.length;
    }

    // Past 0x3f the copy may overwrite the free memory pointer.
    // expect: not supported where anything is checked after it
    /// @custom:requires n <= 0x60
    /// @custom:ensures r == b.length
    function bad_fmp_word(bytes memory b, uint256 n) public view returns (uint256 r) {
        assembly {
            calldatacopy(0x00, 0x00, n)
        }
        r = b.length;
    }

    // Callers would assume its contract with their own memory intact.
    // expect: not supported in a function whose contract callers rely on
    /// @custom:requires n > 0x80
    function bad_contract(uint256 n) public view {
        assembly {
            calldatacopy(0x00, 0x00, n)
        }
    }

    // What the model knows after the copy may be stale, its path condition too: a check after a
    // copy that may leave the scratch space is refused even behind a require.
    // expect: not supported where anything is checked after it
    /// @custom:ensures r == b.length
    function bad_escape_then_require(bytes memory b, uint256 n) public view returns (uint256 r) {
        Copy.raw(n);
        require(n <= 0x40);
        r = b.length;
    }
}
