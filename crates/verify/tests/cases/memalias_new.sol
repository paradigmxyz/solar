// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// A fresh array whose length reads another memory object owns its memory (HashLib.hashMarket).
struct Param {
    address token;
    uint256 lltv;
}

struct Market {
    Param[] params;
}

library Fresh {
    function hashParam(Param memory p) internal pure returns (bytes32) {
        return keccak256(abi.encode(p.token, p.lltv));
    }

    /// @custom:ensures result.length == m.params.length
    function ok_new_from_length(Market memory m) internal pure returns (bytes32[] memory result) {
        result = new bytes32[](m.params.length);
        /// @custom:invariant result.length == m.params.length
        for (uint256 i = 0; i < m.params.length; i++) {
            result[i] = hashParam(m.params[i]);
        }
    }

    // expect: aliased memory is not modelled
    function bad_shared(Market memory m) internal pure returns (Param memory p) {
        require(m.params.length > 0);
        p = m.params[0];
        p.lltv = 1;
    }
}
