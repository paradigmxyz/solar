// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

// `@custom:spec-import PATH` brings a file into the program for specs only: its broadcast lemmas
// and spec functions resolve, and a lemma is assumed only once proved, as for an imported file.

/// @custom:spec-import ./auxiliary/spec_import/SpecLemmas.sol
contract SpecImport {
    /// @custom:broadcast-use SpecLemmas.twiceIsSum
    /// @custom:requires x < 2 ** 100
    /// @custom:ensures result == SpecLemmas.twice(x)
    function ok_lemma(uint256 x) public pure returns (uint256 result) {
        return x + x;
    }

    /// @custom:requires x < 2 ** 100
    /// @custom:ensures result == SpecLemmas.twice(x)
    function bad_without_lemma(uint256 x) public pure returns (uint256 result) {
        return x + x;
    }

    // expect: twiceIsSelf
    /// @custom:broadcast-use SpecLemmas.twiceIsSelf
    /// @custom:ensures result == SpecLemmas.twice(x)
    function bad_false_lemma(uint256 x) public pure returns (uint256 result) {
        return x;
    }
}
