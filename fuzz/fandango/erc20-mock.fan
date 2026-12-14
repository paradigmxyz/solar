<start> ::= '// SPDX-License-Identifier: MIT\npragma solidity ^0.8.20;\n\nimport {ERC20} from "../../token/ERC20/ERC20.sol";\n\ncontract ERC20Mock is ERC20 {\n    constructor() ERC20("ERC20Mock", "E20M") {}\n\n    function mint(address account, uint256 amount) external {\n        ' '_mint(account, amount' <mint> ');\n    }\n\n    function burn(address account, uint256 amount) external {\n        ' '_burn(account, amount' <burn> ');\n    }\n}\n'
<mint> ::= '' | ' + 1' | ' ^ 1' | ' * 2'
<burn> ::= '' | ' + 1' | ' ^ 1' | ' & 255'
