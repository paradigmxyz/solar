pragma solidity ^0.8.0;

interface Observer {
    function record(uint256 amount) external;
}

contract StatefulRoutes {
    uint256 public total;

    function add(uint256 amount) external {
        total += amount;
    }

    function accumulate(uint256[] calldata input, Observer observer)
        external
        returns (uint256[] memory values, uint256 finalTotal)
    {
        values = input;
        uint256[] memory aliasOfValues = values;
        for (uint256 i; i < values.length; ++i) {
            aliasOfValues[i] += i;
            total += values[i];
            observer.record(values[i]);
        }
        finalTotal = total;
    }
}

contract RecordingObserver is Observer {
    StatefulRoutes routes;

    constructor(StatefulRoutes routes_) {
        routes = routes_;
    }

    function record(uint256 amount) external {
        routes.add(amount);
        if (amount == 13) revert();
    }
}
