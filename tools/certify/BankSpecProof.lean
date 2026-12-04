import Verify.Spec.TreeMapNested
import Verify.Spec.TreeSucceeds

namespace SolidCore.Spec

open SolidCore.Refinement SolidCore.Refinement.Generic
open Lean Elab Tactic

/-- Close the remaining frame equality for a quantified account. Select the two
address bounds and the key inequality from the simplified goal. Use the supplied
slot inequality to reduce the conditional store, then transport through the cast. -/
elab "bank_close_other_account " keyNe:ident : tactic => do
  let m ← getMainGoal
  let decl := (← getMCtx).getDecl m
  let some (_, lhs, _) := decl.type.consumeMData.eq?
    | throwError "expected a storage equality"
  unless lhs.isApp && lhs.appArg!.consumeMData.isAppOfArity ``ite 5 do
    throwError "expected a conditional storage update"
  let update := lhs.appArg!.consumeMData
  let #[word, cond, inst, yes, no] := update.getAppArgs
    | throwError "expected a conditional storage update"
  let some (_, left, right) := cond.consumeMData.eq?
    | throwError "expected an equality between mapping slots"
  unless left.getAppNumArgs == 2 && right.getAppNumArgs == 2 do
    throwError "expected mapping slot applications"
  let x := left.appFn!.appArg!
  let y := right.appFn!.appArg!
  let addrBound := mkRawNatLit (2 ^ 160)
  let mut hx := none
  let mut hy := none
  let mut hn := none
  let mut apart := none
  for d in decl.lctx do
    let ty := d.type.consumeMData
    let args := ty.getAppArgs
    if ty.isAppOfArity ``LT.lt 4 && args[3]!.isAppOfArity ``OfNat.ofNat 3 &&
        args[3]!.getAppArgs[1]! == addrBound then
      if args[2]!.consumeMData == x.consumeMData then
        hx := some d.toExpr
      if args[2]!.consumeMData == y.consumeMData then
        hy := some d.toExpr
    if ty.isAppOfArity ``Ne 3 && args[1]!.isApp && args[2]!.isApp &&
        args[1]!.appArg! == y && args[2]!.appArg! == x then
      hn := some d.toExpr
    if d.userName.eraseMacroScopes == keyNe.getId.eraseMacroScopes then
      apart := some d.toExpr
  let (some hxProof, some hyProof, some hnProof, some apartProof) := (hx, hy, hn, apart)
    | throwError "missing a mapping-frame hypothesis"
  let h := mkAppN apartProof #[x, y, hxProof, hyProof, hnProof]
  let u := Lean.Level.succ Lean.Level.zero
  let noAlias := mkAppN (mkConst ``ite_eq_right [u]) #[cond, inst, h, word, yes, no]
  let proof := mkAppN (mkConst ``congrArg [u, u])
    #[word, mkConst ``Int, update, no, lhs.appFn!, noAlias]
  withMainContext do
    let proofType ← Meta.inferType proof
    unless ← Meta.isDefEq proofType decl.type do
      throwError "mapping-frame equality did not match the goal"
    closeMainGoal `bank_close_other_account proof

/-- Prove the fixed-frame postcondition of Bank's erased tree. The hash premise
separates the mapping entries at slot 0 from one another and from total at slot 1.
Decode full return words before simplifying byte evaluation. -/
macro "bank_meets_word " argc:num "[" ds:Lean.Parser.Tactic.simpLemma,* "]"
    hsep:term:max : tactic => do
  -- Reuse the pinned tree evaluator and the two invariant simplifications.
  let #[_, evalTree, _, _, _, _, _, _, evalInvariant, reduceWords, _, _] ←
    meetsSteps ds true false (← invBase)
    | Macro.throwError "unexpected shared mapping proof steps"
  let argSteps ← if argc.getNat == 2 then
    pure #[← `(tactic| all_goals try
      have harg0 := hargs.1
      have harg1 := hargs.2
      simp only [Nat.mod_eq_of_lt harg0, Nat.mod_eq_of_lt (hs _),
        Nat.mod_eq_of_lt (hlt _ _)] at *)]
  else
    pure #[]
  let setup ← seqTactics #[← `(tactic| intro args s iargs pre hl hargs hs hdec hst ht hreq hinv),
    ← `(tactic| simp only [Nat.reducePow] at hs),
    ← chainTactics ((← decodeArgs ds) ++ (← hashLinks (← `(map_inj' $hsep)) (← `(map_ge' $hsep))) ++
      #[← `(tactic| refine ⟨fun hsucc => ?_, fun hne => False.elim (hne rfl)⟩)])]
  let cases ← seqTactics (#[← `(tactic| have hslot (k : Nat) (hk : k < 2 ^ 160) : H k 0 ≠ 1 := by
          have hh := hge 0 (by decide) k hk
          omega),
    ← `(tactic| have hslot' (k : Nat) (hk : k < 2 ^ 160) : 1 ≠ H k 0 := Ne.symm (hslot k hk)),
    ← `(tactic| all_goals try simp only [and_true] at hargs),
    ← `(tactic| all_goals
      have haddrMod (n : Nat) (h : n < 2 ^ 160) : n % 2 ^ 256 = n :=
        Nat.mod_eq_of_lt (by omega)
      simp only [Nat.reducePow] at haddrMod hslot hslot'),
    -- Evaluate the tree but keep encoded return words intact.
    evalTree,
    ← `(tactic| all_goals try
      simp (disch := first | assumption | decide) only [Nat.mod_mod, Nat.mod_eq_of_lt (hs _),
        Nat.mod_eq_of_lt (hlt _ _), haddrMod, hslot, hslot', Nat.mod_eq_of_lt, Nat.reducePow,
        Nat.reduceMod, Nat.reduceLT, ite_mod_nat, ite10_eq_zero_iff, Nat.zero_mod, Decidable.not_not, not_false_eq_true, ite_true, ite_false] at hsucc ⊢),
    ← `(tactic| all_goals try split_ifs at hsucc ⊢),
    ← `(tactic| all_goals try simp_all only [Bool.false_eq_true]),
    ← `(tactic| all_goals try simp only [*, ite_true, ite_false] at ⊢),
    ← `(tactic| all_goals try clear hsucc),
    ← `(tactic| all_goals try simp only [words_byteOf, List.map_nil] at ⊢),
    ← `(tactic| all_goals try dsimp only [List.getElem_cons_zero, List.getElem_cons_succ]),
    ← `(tactic| all_goals try simp only [and_true] at hargs),
    ← `(tactic| all_goals try simp only [WExpr.eval, Generic.BinOp.eval,
      Generic.UnOp.eval, Generic.wordSize, List.getD_cons_zero, List.getD_cons_succ,
      List.head, words, decodeWords, Ty.ofWord, wordMod, Nat.reducePow, Nat.reduceMod,
      Nat.mod_mod, Nat.reduceLT, bind, pure, Option.bind])]
    ++ argSteps ++ #[
    evalInvariant, reduceWords,
    ← `(tactic| all_goals try
      simp (disch := first | exact hlt _ _ | exact hs _ | exact Nat.mod_lt _ (by decide) | assumption | decide)
        only [Nat.cast_ofNat, Int.reduceMod, Int.reduceToNat, Nat.mod_eq_of_lt, Nat.mod_mod, Nat.reducePow,
          toNat_natCast_emod, toNat_ofNat_emod, toNat_zero_emod, toNat_one_emod,
          wordMod, Nat.reduceMul, Nat.reduceMod, Nat.div_one, Nat.reduceDiv, Int.reducePow,
          ite_true, ite_false, hslot, hslot'] at ⊢),
    ← `(tactic| all_goals
      have hmodBound (n : Nat) : n % 2 ^ 256 < 2 ^ 256 := Nat.mod_lt _ (by decide)
      simp only [Nat.reducePow] at hmodBound
      simp only [hmodBound, hs, ite_true, Option.some.injEq, exists_eq_left',
        List.getD_cons_zero, false_implies, implies_true, and_true]),
    ← splitGoals true,
    ← `(tactic| all_goals try
      have haddrword (n : Nat) (hn : n < 2 ^ 160) : ((n : Int) % (2 ^ 256 : Int)).toNat = n := by
        exact toNat_natCast_emod_word (a := n) (by omega)
      simp only [Nat.reducePow, Int.reducePow] at haddrword
      simp (disch := first | assumption | decide) only
        [haddrword, toNat_natCast_emod_ofNat, haddrMod, hslot, hslot', Nat.mod_eq_of_lt (hs _),
          Nat.mod_eq_of_lt, ite_true, ite_false]),
    ← `(tactic| all_goals try clear hreq hinv ht hst),
    ← `(tactic| all_goals try
      have hnowrap (x y : Nat) (hx : x < 2 ^ 256) (hy : y < 2 ^ 256)
          (h : ¬(x+y) % 2 ^ 256 < x) : (x+y) % 2 ^ 256 = x+y := by omega
      simp only [Nat.reducePow] at hnowrap
      simp (disch := first | exact hs _ | assumption) only
        [haddrMod, hslot, hslot', hnowrap, Nat.mod_eq_of_lt, Nat.mod_mod,
         Nat.cast_add, ite_true, ite_false]),
    ← `(tactic| all_goals
      have hkeyNe (x y : Nat) (hx : x < 2 ^ 160) (hy : y < 2 ^ 160)
          (hne : (y : Int) ≠ (x : Int)) : H x 0 ≠ H y 0 := by
        intro h
        have he := (hinj 0 0 (by decide) (by decide) (by decide) (by decide) x y hx hy h).1
        exact hne (congrArg Int.ofNat he.symm)
      simp only [Nat.reducePow] at hkeyNe),
    ← `(tactic| all_goals try
      simp (disch := assumption) only
        [hkeyNe, haddrMod, hslot, hslot', Nat.mod_eq_of_lt, Nat.mod_mod, ite_true, ite_false]),
    ← `(tactic| all_goals try (hash_facts H s hinj hge hlt hs; (try split_ifs) <;> omega)),
    ← `(tactic| all_goals first | bank_close_other_account hkeyNe | rfl | exact True.intro)])
  -- Check the mapping argument while the hash is still a variable.
  let proof ← `(tactic| all_goals (as_aux_lemma => $cases:tactic))
  seqTactics #[setup, proof]

end SolidCore.Spec
