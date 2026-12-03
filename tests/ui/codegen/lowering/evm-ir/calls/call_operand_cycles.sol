//@ compile-flags: -O gas -Zdump=evm-ir-runtime
//@ filecheck:
//@ normalize-stdout-test: "(?s).+" -> ""

// Each call consumes its gas, target, and argument pointer in place and takes the
// rest of its operands from fresh pushes. Pushing each constant where it takes the
// place of a word that has to move up settles two words per swap, instead of
// pushing every constant first and then permuting.
//
// `join` forwards the gas left, which each call reads last, right before the call.
// CHECK-LABEL: @module Vaults_runtime
// CHECK: extcodesize
// CHECK: jumpi
// CHECK-NEXT: push 0
// CHECK-NEXT: push 0
// CHECK-NEXT: push 68
// CHECK-NEXT: dup 6
// CHECK-NEXT: push 0
// CHECK-NEXT: dup 10
// CHECK-NEXT: gas
// CHECK-NEXT: call
// CHECK: extcodesize
// CHECK: jumpi
// CHECK-NEXT: push 0
// CHECK-NEXT: push 0
// CHECK-NEXT: push 100
// CHECK-NEXT: dup 6
// CHECK-NEXT: push 0
// CHECK-NEXT: dup 6
// CHECK-NEXT: gas
// CHECK-NEXT: call
// `joinWithGas` reads each gas operand, an explicit `gasleft()`, before the arguments are
// encoded, so it is one of the words that move.
// CHECK: extcodesize
// CHECK: jumpi
// CHECK-NEXT: push 0
// CHECK-NEXT: push 0
// CHECK-NEXT: push 68
// CHECK-NEXT: dup 7
// CHECK-NEXT: push 0
// CHECK-NEXT: dup 6
// CHECK-NEXT: dup 12
// CHECK-NEXT: call
// CHECK: extcodesize
// CHECK: jumpi
// CHECK-NEXT: push 0
// CHECK-NEXT: swap 3
// CHECK-NEXT: swap 4
// CHECK-NEXT: push 0
// CHECK-NEXT: push 0
// CHECK-NEXT: swap 4
// CHECK-NEXT: push 100
// CHECK-NEXT: swap 4
// CHECK-NEXT: call
interface Token {
    function burnFrom(address from, uint256 amount) external;
}

interface Nft {
    function transferFrom(address from, address to, uint256 id) external;
}

contract Vaults {
    struct Vault {
        Nft nft;
        uint256 id;
        uint256 supply;
        Token token;
    }

    mapping(uint256 => Vault) vaults;

    function join(uint256 key) external {
        Vault memory vault = vaults[key];
        vault.token.burnFrom(msg.sender, vault.supply);
        vault.nft.transferFrom(address(this), msg.sender, vault.id);
    }

    function joinWithGas(uint256 key) external {
        Vault memory vault = vaults[key];
        vault.token.burnFrom{gas: gasleft()}(msg.sender, vault.supply);
        vault.nft.transferFrom{gas: gasleft()}(address(this), msg.sender, vault.id);
    }
}
