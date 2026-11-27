// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;
// Member calls run the function the compiler's type checker resolves: overloads whose parameter
// types differ only in what the verifier erases (a user-defined value type and its underlying
// type, string and bytes) or in what a value cannot show (uint256 and address) are told apart
// by the declared types, for using-for, library, super and this calls alike.

type W is uint256;

library U {
    function f(W x) internal pure returns (uint256) {
        return W.unwrap(x) + 1;
    }

    function f(uint256 x) internal pure returns (uint256) {
        return x + 2;
    }

    function g(string memory) internal pure returns (uint256) {
        return 10;
    }

    function g(bytes memory) internal pure returns (uint256) {
        return 20;
    }

    // Receivers of one type: the second argument's declared type picks.
    function add(uint256[1] storage s, uint256 v) internal {
        s[0] += v;
    }

    function add(uint256[1] storage, W) internal pure {}
}

library OnW {
    function h(W x) internal pure returns (uint256) {
        return W.unwrap(x) + 100;
    }
}

library OnUint {
    function h(uint256 x) internal pure returns (uint256) {
        return x + 200;
    }
}

function addOne(uint256 x) pure returns (uint256) {
    return x + 1;
}

contract UsingErased {
    using U for W;
    using U for uint256;
    using U for string;
    using U for bytes;
    using U for uint256[1];
    using {OnW.h} for W;
    using {OnUint.h} for uint256;
    using {addOne} for uint256;

    uint256[1] internal slots;

    /// @custom:ensures r == 7
    function ok_using_uint() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.f();
    }

    /// @custom:ensures r == 6
    function bad_using_uint() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.f();
    }

    /// @custom:ensures r == 6
    function ok_using_udvt() public pure returns (uint256 r) {
        W w = W.wrap(5);
        r = w.f();
    }

    /// @custom:ensures r == 20
    function ok_using_bytes() public pure returns (uint256 r) {
        bytes memory b = "a";
        r = b.g();
    }

    // g(string) is declared first: a pick by value takes it for a bytes receiver.
    /// @custom:ensures r == 10
    function bad_using_bytes() public pure returns (uint256 r) {
        bytes memory b = "a";
        r = b.g();
    }

    /// @custom:ensures r == 10
    function ok_using_string() public pure returns (uint256 r) {
        string memory s = "a";
        r = s.g();
    }

    // add(.., uint256) is declared first and writes; add(.., W) does not.
    /// @custom:ensures slots[0] == old(slots[0])
    function ok_using_second_arg() public {
        slots.add(W.wrap(3));
    }

    /// @custom:ensures slots[0] == old(slots[0])
    function bad_using_second_arg() public {
        slots.add(3);
    }

    // The loop's writes are those of the overload that runs, add(.., W), which writes nothing.
    /// @custom:requires m < 100
    /// @custom:ensures slots[0] == old(slots[0])
    function ok_using_loop(uint256 m) public {
        /// @custom:invariant i <= m
        for (uint256 i = 0; i < m; i++) {
            slots.add(W.wrap(i));
        }
    }

    /// @custom:requires m < 100 && slots[0] < 100
    /// @custom:ensures slots[0] == old(slots[0])
    function bad_using_loop(uint256 m) public {
        /// @custom:invariant i <= m
        for (uint256 i = 0; i < m; i++) {
            slots.add(1);
        }
    }

    // using {L.f} for T from two libraries: one name, receivers that erase alike.
    /// @custom:ensures r == 205
    function ok_using_list() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.h();
    }

    /// @custom:ensures r == 105
    function bad_using_list() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.h();
    }

    /// @custom:ensures r == 105
    function ok_using_list_udvt() public pure returns (uint256 r) {
        r = W.wrap(5).h();
    }

    // A free function attached by using {f} for T.
    /// @custom:ensures r == 6
    function ok_using_free() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.addOne();
    }

    /// @custom:ensures r == 5
    function bad_using_free() public pure returns (uint256 r) {
        uint256 x = 5;
        r = x.addOne();
    }
}

contract LibraryErased {
    /// @custom:ensures r == 6
    function ok_lib_udvt() public pure returns (uint256 r) {
        r = U.f(W.wrap(5));
    }

    /// @custom:ensures r == 7
    function bad_lib_udvt() public pure returns (uint256 r) {
        r = U.f(W.wrap(5));
    }

    /// @custom:ensures r == 7
    function ok_lib_uint() public pure returns (uint256 r) {
        r = U.f(uint256(5));
    }

    /// @custom:ensures r == 20
    function ok_lib_bytes() public pure returns (uint256 r) {
        r = U.g(bytes("a"));
    }

    /// @custom:ensures r == 10
    function bad_lib_bytes() public pure returns (uint256 r) {
        r = U.g(bytes("a"));
    }
}

contract SA {
    uint256 internal a;
    uint256 internal b;

    function f(W x) internal pure virtual returns (uint256) {
        return W.unwrap(x) + 1;
    }

    function f(uint256 x) internal pure virtual returns (uint256) {
        return x + 2;
    }

    function bump(W) internal virtual {
        a += 1;
    }

    function bump(uint256) internal virtual {
        b += 1;
    }
}

contract SB is SA {
    function f(uint256 x) internal pure virtual override returns (uint256) {
        return x + 3;
    }

    /// @custom:ensures r == 6
    function ok_super_udvt() public pure returns (uint256 r) {
        r = super.f(W.wrap(5));
    }

    /// @custom:ensures r == 7
    function bad_super_udvt() public pure returns (uint256 r) {
        r = super.f(W.wrap(5));
    }

    /// @custom:ensures r == 7
    function ok_super_uint() public pure returns (uint256 r) {
        r = super.f(uint256(5));
    }

    // The loop's writes are those of bump(W): b keeps its value.
    /// @custom:requires m < 100 && a < 100
    /// @custom:ensures b == old(b)
    function ok_super_loop(uint256 m) public {
        /// @custom:invariant i <= m && a == old(a) + i
        for (uint256 i = 0; i < m; i++) {
            super.bump(W.wrap(i));
        }
    }

    /// @custom:requires m < 100 && b < 100
    /// @custom:ensures b == old(b)
    function bad_super_loop(uint256 m) public {
        /// @custom:invariant i <= m
        for (uint256 i = 0; i < m; i++) {
            super.bump(i);
        }
    }
}

// SB defines only f(uint256): super.f(W) from SC still reaches SA's f(W), the nearest
// definition of that overload, not SB's nearer f(uint256).
contract SC is SB {
    /// @custom:ensures r == 6
    function ok_super_skip() public pure returns (uint256 r) {
        r = super.f(W.wrap(5));
    }

    /// @custom:ensures r == 8
    function bad_super_skip() public pure returns (uint256 r) {
        r = super.f(W.wrap(5));
    }
}

// super runs the next definition in the running contract's linearization (DD, DC, DB, DA), not
// in the declaring contract's: the compiler resolves DB's super.f to DA's, but in DD it runs
// after DC's and before DA's. The compiler's answer only picks the overload.
contract DA {
    function f(W x) internal pure virtual returns (uint256) {
        return W.unwrap(x);
    }

    function f(uint256) internal pure virtual returns (uint256) {
        return 1;
    }
}

contract DB is DA {
    function f(uint256 x) internal pure virtual override returns (uint256) {
        return super.f(x) + 10;
    }
}

contract DC is DA {
    function f(uint256 x) internal pure virtual override returns (uint256) {
        return super.f(x) + 100;
    }
}

contract DD is DB, DC {
    function f(uint256 x) internal pure override(DB, DC) returns (uint256) {
        return super.f(x);
    }

    /// @custom:ensures r == 111
    function ok_super_diamond() public pure returns (uint256 r) {
        r = f(uint256(5));
    }

    /// @custom:ensures r == 101
    function bad_super_diamond() public pure returns (uint256 r) {
        r = f(uint256(5));
    }
}

contract ThisOverloads {
    uint256 public n;

    function f(uint256 x) external pure returns (uint256) {
        return x + 1;
    }

    function f(address) external returns (uint256) {
        n += 1;
        return 7;
    }

    function v(uint256) external pure returns (uint256) {
        return 1;
    }

    function v(address) external pure returns (uint256) {
        return 2;
    }

    /// @custom:ensures n == old(n)
    function ok_this_static() external {
        this.f(uint256(5));
    }

    // f(address) writes n: its call is no static call, whichever overload is declared first.
    /// @custom:ensures n == old(n)
    function bad_this_static() external {
        this.f(address(this));
    }

    /// @custom:ensures r
    function ok_this_view() external view returns (bool r) {
        r = this.v(uint256(5)) == this.v(uint256(5));
    }

    // Two overloads answer apart, even for arguments of one word.
    /// @custom:ensures r
    function bad_this_view() external view returns (bool r) {
        r = this.v(uint256(5)) == this.v(address(uint160(5)));
    }
}
