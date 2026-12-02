import SolarTV.EVMIR.State.Observe
import SolarTV.EVMIR.State.Transactions.Storage

/-! Explicit-world refinement at a settled Amsterdam frame boundary. Effects
compare persistent observations. Exact mode also compares the complete meter
and refund. Refinement permits savings from either pool, subject to the
settled signed state charge and spill checks. -/

namespace SolarTV.EVM.State.Amsterdam

abbrev Run := Except String Outcome

def equivalent (cfg : Config) (policy : Policy) (before after : Run) : Prop :=
  match before, after with
  | .ok a, .ok b =>
    match policy with
    | .effects => observe cfg .effects a.result = observe cfg .effects b.result
    | .exact => observe cfg .exact a.result = observe cfg .exact b.result ∧ a.meter = b.meter
    | .refine =>
      a.result.stop = .outOfGas ∨
        (observe cfg .effects a.result = observe cfg .effects b.result ∧
          a.result.world.refund = b.result.world.refund ∧
          a.meter.execution ≤ b.meter.execution ∧ a.meter.reservoir ≤ b.meter.reservoir ∧
          b.meter.stateSpent ≤ a.meter.stateSpent ∧ b.meter.stateSpilled ≤ a.meter.stateSpilled)
  | _, _ => False

instance (cfg : Config) (policy : Policy) (before after : Run) :
    Decidable (equivalent cfg policy before after) := by
  unfold equivalent
  split
  · cases policy <;> infer_instance
  · infer_instance

def describe (cfg : Config) (run : Run) : String :=
  match run with
  | .error reason => "unsupported: " ++ reason
  | .ok outcome =>
    let m := outcome.meter
    let components := #[Lean.toJson m.execution, Lean.toJson m.reservoir,
      Lean.toJson m.stateSpent, Lean.toJson m.stateSpilled]
    let observation := observe cfg .exact outcome.result
    (Lean.Json.arr (observation.jsonFields.push (.arr components))).compress

end SolarTV.EVM.State.Amsterdam
