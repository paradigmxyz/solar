// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A loop that writes much state has more pairwise candidate relations than inference keeps;
// the contract invariants are kept ahead of them, so the external call in the next iteration
// still finds them (Midnight's multicall lost every invariant this way).
/// @custom:invariant a == b + 5
contract InferCap {
    uint256 a = 5;
    uint256 b;
    uint256 v0;
    uint256 v1;
    uint256 v2;
    uint256 v3;
    uint256 v4;
    uint256 v5;
    uint256 v6;
    uint256 v7;
    uint256 v8;
    uint256 v9;
    uint256 v10;
    uint256 v11;
    uint256 v12;
    uint256 v13;
    uint256 v14;
    uint256 v15;
    uint256 v16;
    uint256 v17;
    uint256 v18;
    uint256 v19;
    uint256 v20;
    uint256 v21;
    uint256 v22;
    uint256 v23;
    uint256 v24;
    uint256 v25;
    uint256 v26;
    uint256 v27;
    uint256 v28;
    uint256 v29;

    function ok_loop(address t, uint256 n) external {
        require(n < 100);
        for (uint256 i = 0; i < n; i++) {
            (bool s, ) = t.call("");
            require(s);
            require(v0 < 2 ** 200);
            v0 = v1 % 7;
            v1 = v2 % 7;
            v2 = v3 % 7;
            v3 = v4 % 7;
            v4 = v5 % 7;
            v5 = v6 % 7;
            v6 = v7 % 7;
            v7 = v8 % 7;
            v8 = v9 % 7;
            v9 = v10 % 7;
            v10 = v11 % 7;
            v11 = v12 % 7;
            v12 = v13 % 7;
            v13 = v14 % 7;
            v14 = v15 % 7;
            v15 = v16 % 7;
            v16 = v17 % 7;
            v17 = v18 % 7;
            v18 = v19 % 7;
            v19 = v20 % 7;
            v20 = v21 % 7;
            v21 = v22 % 7;
            v22 = v23 % 7;
            v23 = v24 % 7;
            v24 = v25 % 7;
            v25 = v26 % 7;
            v26 = v27 % 7;
            v27 = v28 % 7;
            v28 = v29 % 7;
            v29 = v0 % 7;
        }
    }

    function setBoth(uint256 x) external {
        require(x < 2 ** 200);
        a = x + 5;
        b = x;
    }
}
