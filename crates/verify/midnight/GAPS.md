# solar-verify gaps found by the Midnight port

## calls

- **Ghosts are havocked by every non-view external call, so per-frame call counting is not expressible.**
  Certora's ExternalCalls/Reentrancy/ReentrancyView count CALL/STATICCALL/DELEGATECALL and SLOAD/SSTORE
  per frame with opcode hooks (callees unresolved). A contract ghost counter `callsTo[t]` is lost at the
  next external call (vc.rs external_call havocs every state variable, ghosts included), so take's "loan
  token called exactly twice" cannot be stated. Asked: frame-local ghosts (not havocked by external calls,
  arbitrary at entry), or built-in per-frame counters `__calls[a]`, `__staticcalls[a]`,
  `__delegatecalls[a]` and a store-after-call flag, the hook equivalents.
- **A library loop invariant cannot name the host contract's storage.** HashLib.isLeaf's loop needs
  `!node(leafHash) ==> !node(currentHash)` over OfferTree's `tree` for membershipSoundness; when the
  library is inlined into OfferTree the spec still resolves names in the library ("unknown identifier
  tree"). Repro: harness/OfferTreeMembership.sol with alt/OfferTree.spec.
- **HashLib.hashMarket is not modelled**: "write through memory reference collateralParamsHashes, which may
  share its memory with another reference" (HashLib.sol:156: a fresh `new bytes32[](n)` written in a loop,
  then hashed by assembly keccak256 over the array's memory). Blocks HashLib.hashOffer, OfferTree.newLeaf
  and hashOffer.
- **Created market facts at later calls.** CreatedMarkets.spec proves each collateral entry well formed where
  touchMarket creates the market. A later call names the market by value; that it equals the created one
  follows from id injectivity, but a Market (dynamic array inside) cannot be quantified over and its
  abi.encode is not injective in the model, so liquidate cannot use those facts. NoDivisionByZero assumes
  them at liquidate's entry (as Certora's summaries do).
- **Advisory "no execution can return" check burns the full --timeout** with quantified invariants:
  OfferTree.isEmpty takes 61s at --timeout 60000 and 1.2s at --timeout 1000, same verdict.
