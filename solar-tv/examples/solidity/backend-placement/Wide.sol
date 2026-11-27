pragma solidity ^0.8.0;

contract Wide {
    function z(
        uint256 a0,
        uint256 a1,
        uint256 a2,
        uint256 a3,
        uint256 a4,
        uint256 a5,
        uint256 a6,
        uint256 a7,
        uint256 a8,
        uint256 a9,
        uint256 a10,
        uint256 a11,
        uint256 a12,
        uint256 a13,
        uint256 a14,
        uint256 a15,
        uint256 a16
    ) internal pure returns (uint256) {
        unchecked {
            return (a0 * 2) ^
                (a1 * 3) ^
                (a2 * 4) ^
                (a3 * 5) ^
                (a4 * 6) ^
                (a5 * 7) ^
                (a6 * 8) ^
                (a7 * 9) ^
                (a8 * 10) ^
                (a9 * 11) ^
                (a10 * 12) ^
                (a11 * 13) ^
                (a12 * 14) ^
                (a13 * 15) ^
                (a14 * 16) ^
                (a15 * 17) ^
                (a16 * 18);
        }
    }

    function h(
        uint256 a0,
        uint256 a1,
        uint256 a2,
        uint256 a3,
        uint256 a4,
        uint256 a5,
        uint256 a6,
        uint256 a7,
        uint256 a8,
        uint256 a9,
        uint256 a10,
        uint256 a11,
        uint256 a12,
        uint256 a13,
        uint256 a14,
        uint256 a15,
        uint256 a16
    ) internal pure returns (uint256) {
        unchecked {
            return z(
                a16 + 1,
                a15 + 2,
                a14 + 3,
                a13 + 4,
                a12 + 5,
                a11 + 6,
                a10 + 7,
                a9 + 8,
                a8 + 9,
                a7 + 10,
                a6 + 11,
                a5 + 12,
                a4 + 13,
                a3 + 14,
                a2 + 15,
                a1 + 16,
                a0 + 17
            );
        }
    }

    function f(
        uint256 a0,
        uint256 a1,
        uint256 a2,
        uint256 a3,
        uint256 a4,
        uint256 a5,
        uint256 a6,
        uint256 a7,
        uint256 a8,
        uint256 a9,
        uint256 a10,
        uint256 a11,
        uint256 a12,
        uint256 a13,
        uint256 a14,
        uint256 a15,
        uint256 a16
    ) external pure returns (uint256) {
        unchecked {
            return h(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15, a16) + 1;
        }
    }

    function g(
        uint256 a0,
        uint256 a1,
        uint256 a2,
        uint256 a3,
        uint256 a4,
        uint256 a5,
        uint256 a6,
        uint256 a7,
        uint256 a8,
        uint256 a9,
        uint256 a10,
        uint256 a11,
        uint256 a12,
        uint256 a13,
        uint256 a14,
        uint256 a15,
        uint256 a16
    ) external pure returns (uint256) {
        unchecked {
            return h(a0, a1, a2, a3, a4, a5, a6, a7, a8, a9, a10, a11, a12, a13, a14, a15, a16) + 2;
        }
    }
}
