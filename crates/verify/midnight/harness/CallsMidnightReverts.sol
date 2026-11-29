// SPDX-License-Identifier: MIT
// Midnight for alt/Reverts.spec: mulDivDown/mulDivUp opaque (specs/Math.spec) with
// only the zero and argument-below-denominator lemmas of harness/MulDivLemmas.sol, so the oracle loops carry no
// nonlinear arithmetic.
pragma solidity 0.8.34;

import {Midnight} from "../src/Midnight.sol";
import {CallsKnobs} from "./CallsKnobs.sol";
import {CallsBitLemmas} from "./CallsBitLemmas.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";

/// @custom:broadcast-use MulDivLemmas.axiomMathMulDivDownZeroA MulDivLemmas.axiomMathMulDivDownZeroB MulDivLemmas.axiomMathMulDivUpZeroA MulDivLemmas.axiomMathMulDivUpZeroB MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorA MulDivLemmas.axiomMathMulDivDownArgumentLesserThanDenominatorB MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorA MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB
contract CallsMidnightReverts is Midnight {}
