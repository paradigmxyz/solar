// SPDX-License-Identifier: MIT
// Midnight with UtilsLib's mulDiv definitions (harness/MulDivLemmas.sol) in every
// proof, for the alt/ spec trees that include specs/Math.spec (run-alt.sh).
pragma solidity 0.8.34;

import {Midnight} from "../src/Midnight.sol";
import {CallsKnobs} from "./CallsKnobs.sol";
import {CallsBitLemmas} from "./CallsBitLemmas.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// @custom:broadcast-use MulDivLemmas.MulDivDef
contract CallsMidnightMath is Midnight {}
