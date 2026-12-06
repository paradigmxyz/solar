contract B {
    uint x;

    constructor() {
        x = 1;
    }
}

contract C is B() {
    function f() external {
        x = 2;
    }
}

contract D is B {
    constructor() B() {}

    function f() external {
        x = 3;
    }
}

contract P {
    uint y;

    constructor(uint v) {
        y = v;
    }
}

contract E is P(7) {
    function f() external {
        y = 1;
    }
}

contract F is P {
    constructor() P(8) {}

    function f() external {
        y = 2;
    }
}
