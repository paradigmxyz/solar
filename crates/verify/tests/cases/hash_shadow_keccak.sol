// A function of the code named keccak256 is what a call of that name runs: the call is not the
// builtin hash, so no constant of the builtin's is taken for its result.
pragma solidity ^0.8.0;

contract ShadowKeccak {
    bytes constant INPUT = "ok";

    function keccak256(bytes memory) internal pure returns (bytes32) {
        return bytes32(0);
    }

    /// @custom:ensures result == 0x14502d3ab34ae28d404da8f6ec0501c6f295f66caa41e122cfa9b1291bc0f9e8
    function bad_fold() public pure returns (bytes32 result) {
        return keccak256(INPUT);
    }
}
