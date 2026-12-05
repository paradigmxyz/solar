// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// Real ghosts: exact arithmetic in the proof, never in code. Each deposit adds
// amount * p / q to the ghost; the sum stays exactly total * p / q, which an integer ghost with
// integer division does not (it rounds each term down).
/// @custom:ghost real scaled
/// @custom:invariant q > 0
/// @custom:invariant scaled == real(total) * p / q
contract RealScale {
    uint256 internal p = 1;
    uint256 internal q = 1;
    uint256 internal total;

    // The scale changes only while nothing is deposited.
    function ok_setScale(uint256 np, uint256 nq) public {
        require(total == 0 && nq > 0);
        p = np;
        q = nq;
    }

    function ok_deposit(uint256 a) public {
        /// @custom:ghost scaled = scaled + real(a) * p / q
        total += a;
    }

    function ok_withdraw(uint256 a) public {
        /// @custom:ghost scaled = scaled - real(a) * p / q
        total -= a;
    }

    /// @custom:ensures real(x) / 2 * 2 == x
    /// @custom:ensures real(x) / 3 + real(x) / 3 + real(x) / 3 == x
    /// @custom:ensures x > 0 ==> real(x) / (x + 1) < 1
    /// @custom:ensures real(7) / 2 > 3 && real(7) / 2 < 4
    function ok_exact(uint256 x) public pure {}

    // Division by zero is 0, a definition: no claim follows from it.
    // expect: postcondition
    /// @custom:ensures real(a) / b * b == a
    function bad_div_zero(uint256 a, uint256 b) public pure {}

    // expect: postcondition
    /// @custom:ensures real(7) / 2 == 3
    function bad_floor(uint256 x) public pure {}

    // expect: postcondition
    /// @custom:ensures real(x) / 3 * 3 == x + 1
    function bad_identity(uint256 x) public pure {}

    // A rational is never a value of code.
    // expect: unknown function
    function bad_code(uint256 x) public pure returns (uint256) {
        return real(x) > 0 ? 1 : 0;
    }

    // A rational where an integer goes (a cast, an index, an argument) is refused.
    // expect: a rational value used where no rational goes
    /// @custom:ensures uint256(real(1) / 2) * 2 == 1
    function bad_cast() public pure {}

    // expect: a rational value used where no rational goes
    /// @custom:ensures half(real(1) / 2) == 0
    function bad_arg() public pure {}

    function half(uint256 x) internal pure returns (uint256) {
        return x / 2;
    }

    // A loop updating a rational ghost.
    function ok_loop(uint256 n) public {
        for (uint256 i = 0; i < n; i++) {
            /// @custom:ghost scaled = scaled + real(1) * p / q
            total += 1;
        }
    }
}

// A mapping to reals: each user's exact share at a fixed rate.
/// @custom:ghost mapping(address => real) share
/// @custom:ghost real sum
/// @custom:invariant forall address u :: share[u] == real(credit[u]) * 3 / 7
/// @custom:invariant sum == real(total) * 3 / 7
contract RealShares {
    uint256 internal total;
    mapping(address => uint256) internal credit;

    function ok_deposit(uint256 a) public {
        /// @custom:ghost share[msg.sender] = share[msg.sender] + real(a) * 3 / 7
        credit[msg.sender] += a;
        /// @custom:ghost sum = sum + real(a) * 3 / 7
        total += a;
    }

    function ok_move(address to, uint256 a) public {
        /// @custom:ghost share[msg.sender] = share[msg.sender] - real(a) * 3 / 7
        credit[msg.sender] -= a;
        /// @custom:ghost share[to] = share[to] + real(a) * 3 / 7
        credit[to] += a;
    }

    // expect: invariant
    function bad_mint(uint256 a) public {
        /// @custom:ghost sum = sum + real(a) / 2
        total += a;
    }
}

// The same invariant with an integer ghost and integer division fails: each deposit rounds
// its own term down.
/// @custom:ghost uint256 scaled
/// @custom:invariant q > 0
/// @custom:invariant scaled == total * p / q
contract IntScale {
    uint256 internal p = 1;
    uint256 internal q = 1;
    uint256 internal total;

    function setScale(uint256 np, uint256 nq) public {
        require(total == 0 && nq > 0);
        p = np;
        q = nq;
    }

    // expect: invariant
    function bad_deposit(uint256 a) public {
        /// @custom:ghost scaled = scaled + a * p / q
        total += a;
    }
}
