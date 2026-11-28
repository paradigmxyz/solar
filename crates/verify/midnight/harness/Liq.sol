// SPDX-License-Identifier: MIT
pragma solidity ^0.8.0;

import {Midnight} from "../src/Midnight.sol";
import {MulDivLemmas} from "./MulDivLemmas.sol";
import {LiqLemmas} from "./LiqLemmas.sol";

/// Midnight with the liq area's lemmas in scope: verifies Midnight's functions (inherited, as its
/// own) against every spec, with the mulDiv lemmas the liquidation specs rest on.
/// @custom:group LiqMulDiv MulDivLemmas.axiomMathMulDivDownRoundsDown MulDivLemmas.axiomMathMulDivDownTightBound MulDivLemmas.axiomMathMulDivUpRoundsUp MulDivLemmas.axiomMathMulDivUpTightBound MulDivLemmas.axiomMathMulDivUpUpperBound MulDivLemmas.axiomMathMulDivUpArgumentLesserThanDenominatorB LiqLemmas.wadSquaredOverAtMostWad LiqLemmas.scaleUpAtLeast
/// @custom:broadcast-use LiqMulDiv
contract MidnightLiq is Midnight {}

/// NoDebtWithoutCollateral.spec's lockedOrNoDebtWithoutCollateral: a position with an empty
/// collateral bitmap has no debt, unless it is under the liquidation lock (a seller during take's
/// callbacks). In liquidate, seizing a last collateral repays at least the debt left after the bad
/// debt is realized: MonotoneD and InverseUpDown of mulDivUp/mulDivDown (Certora's preserved block).
/// @custom:invariant forall bytes32 i, address u :: liquidationLocked(i, u) || (position[i][u].collateralBitmap == 0 ==> position[i][u].debt == 0)
/// @custom:broadcast-use LiqMulDiv MulDivLemmas.axiomMathMulDivUpMonotoneA MulDivLemmas.axiomMathMulDivUpMonotoneD MulDivLemmas.axiomMathMulDivInverseUpDown
contract MidnightNoDebt is Midnight {}
