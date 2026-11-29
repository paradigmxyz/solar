// SPDX-License-Identifier: MIT
// Midnight with the calls-area knobs in scope, for the alt/ spec trees
// (run-alt.sh). Every Midnight function is verified as this contract's own.
pragma solidity 0.8.34;

import {Midnight} from "../src/Midnight.sol";
import {CallsKnobs} from "./CallsKnobs.sol";
import {CallsBitLemmas} from "./CallsBitLemmas.sol";
import {CallsNmoLemmas} from "./CallsNmoLemmas.sol";

contract CallsMidnight is Midnight {}
