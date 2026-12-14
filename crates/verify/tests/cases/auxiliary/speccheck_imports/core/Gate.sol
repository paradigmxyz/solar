pragma solidity ^0.8.20;

import {Side} from "../Types.sol";

abstract contract Gate {
    /// Tested where a contract that inherits it deploys, and `Side` is there the type it is here.
    /// @custom:trusted
    /// @custom:ensures result == (side == Side.Credit)
    function skipped_open(Side side) internal pure returns (bool result) {
        result = side == Side.Credit;
    }
}

/// Its `Side` hides the file-level one in a contract that inherits it.
abstract contract Masks {
    enum Side {
        None,
        Left,
        Right
    }

    Side public mask;
}
