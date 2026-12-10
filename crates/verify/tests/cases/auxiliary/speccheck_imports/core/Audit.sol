pragma solidity ^0.8.20;

import {Bank} from "../../../speccheck_imports.sol";

/// Imports the checked file back, three levels up: the cycle closes on the file under test.
interface IAuditor {
    function audit(Bank bank) external view returns (bool);
}
