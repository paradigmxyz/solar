// SPDX-License-Identifier: MIT
pragma solidity ^0.8.20;

/// @title A base with documented entry points.
interface IVault {
    /// @notice Deposits `amount`.
    /// @param amount How much.
    function deposit(uint256 amount) external;
}

library Math {
    function twice(uint256 x) internal pure returns (uint256) {
        return x * 2;
    }

    function shared(uint256 x) public pure returns (uint256) {
        return x + 1;
    }
}

abstract contract Base {
    uint256 public total;
    address internal owner;

    event Moved(address indexed from, uint256 amount);
    event Raw(uint256 value) anonymous;

    modifier times(uint256 n) {
        for (uint256 i = 0; i < n; ++i) {
            total += 1;
        }
        _;
    }

    function base() public virtual returns (uint256) {
        return total;
    }
}

/// @title Facts
/// @custom:invariant total >= 0
contract Facts is Base, IVault {
    enum Mode { Off, On, Auto }

    struct Pair {
        uint128 a;
        bool b;
    }

    uint256 public immutable start;
    address public immutable creator;
    mapping(address => uint256) public balances;
    Mode public mode;

    constructor(uint256 s) payable {
        start = s;
        creator = msg.sender;
        for (uint256 j; j < 3; j++) {
            total += j;
        }
    }

    /// @inheritdoc IVault
    function deposit(uint256 amount) external override times(2) {
        balances[msg.sender] += amount;
        emit Moved(msg.sender, amount);
    }

    /// @notice Sums the first `n` words.
    /// @custom:requires n <= 10
    function sum(uint256 n) external pure returns (uint256 acc) {
        /// @custom:invariant acc <= i * 10
        for (uint256 i = 0; i < n; i++) {
            acc += 10;
        }
    }

    function countdown(uint256 n) external pure returns (uint256 k) {
        while (n > 0) {
            unchecked {
                n--;
            }
            k++;
        }
    }

    function nested(uint8 n) external pure returns (uint256 r) {
        for (uint8 i = 0; i < 4; i++) {
            for (uint8 j = i; j != n; j++) {
                if (j == 9) break;
                r++;
            }
        }
    }

    function setMode(Mode m, bytes4 tag, uint16[2] calldata xs, Pair calldata p) external {
        require(tag != bytes4(0), "tag");
        mode = m;
        total = xs[0] + xs[1] + p.a;
    }

    function names() external pure returns (string memory) {
        return "facts";
    }

    function list(uint256[] calldata xs) external pure returns (uint256[] memory) {
        return xs;
    }

    /// @custom:decreases n
    function fact(uint256 n) public pure returns (uint256) {
        return n == 0 ? 1 : n * fact(n - 1);
    }

    function even(uint256 n) public pure returns (bool) {
        return n == 0 ? true : odd(n - 1);
    }

    function odd(uint256 n) public pure returns (bool) {
        return n == 0 ? false : even(n - 1);
    }

    function pay(address payable to) external {
        to.transfer(address(this).balance);
        (bool ok,) = to.call("");
        require(ok);
    }

    function make() external returns (address) {
        return address(new Child());
    }

    function ask(IVault v) external {
        v.deposit(1);
        try v.deposit(2) {} catch {}
    }

    function lib(uint256 x) external pure returns (uint256) {
        return Math.twice(x) + Math.shared(x);
    }

    function raw() external view returns (uint256 r) {
        assembly {
            r := sload(0)
        }
        r += gasleft();
    }

    function base() public override returns (uint256) {
        return super.base() + 1;
    }

    receive() external payable {}

    fallback() external {}
}

contract Child {
    uint256 public x = 1;
}
