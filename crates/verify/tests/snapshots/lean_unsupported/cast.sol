// SPDX-License-Identifier: UNLICENSED
pragma solidity ^0.8.28;
contract C {
    uint256 v;
    // expect: conversion not exported
    /// @custom:ensures bytes32(v) != 0
    function f() external {}
}
