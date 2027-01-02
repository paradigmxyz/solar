//@ codegen-matrix: standard
//@ run-call: token 0 => 0x6b175474e89094c44da98b954eedeac495271d0f
//@ run-call: token 1 => 0xa0b86991c6218b36c1d19d4a2e9eb0ce3606eb48
//@ run-call: token 5 => 0x514910771af9ca656af840dff83e8264ecf986ca
//@ run-call: token 6 => 0x7a250d5630b4cf539739df2c5dacb4c659f2488d
//@ run-call: token 7 => 0x7a250d5630b4cf539739df2c5dacb4c659f2488d
//@ run-call: token 8 => 0x7a250d5630b4cf539739df2c5dacb4c659f2488d
//@ run-call-fail: token 9

pragma solidity ^0.8.24;

// Three ids share one token address, which `-Osize` keeps on the stack across the
// switch in the dispatch entry.
contract C {
    function count() external pure returns (uint256) {
        return 9;
    }

    function token(uint256 id) external pure returns (address r) {
        assembly ("memory-safe") {
            switch id
            case 0 { r := 0x6B175474E89094C44Da98b954EedeAC495271d0F }
            case 1 { r := 0xA0b86991c6218b36c1d19D4a2e9Eb0cE3606eB48 }
            case 2 { r := 0xC02aaA39b223FE8D0A0e5C4F27eAD9083C756Cc2 }
            case 3 { r := 0xdAC17F958D2ee523a2206206994597C13D831ec7 }
            case 4 { r := 0x2260FAC5E5542a773Aa44fBCfeDf7C193bc2C599 }
            case 5 { r := 0x514910771AF9Ca656af840dff83E8264EcF986CA }
            case 6 { r := 0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D }
            case 7 { r := 0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D }
            case 8 { r := 0x7a250d5630B4cF539739dF2C5dAcb4c659F2488D }
            default { revert(0, 0) }
        }
    }
}
