import WETHSymbolic.SourceModel

namespace Certified.WETHSymbolic.SourceProof

open SolarTV SolidCore.Refinement SolidCore.Refinement.Generic

set_option Elab.async false
set_option maxRecDepth 100000
set_option maxHeartbeats 6000000

def depositCheck := checkDepositRule depositRule
def receiveCheck := checkReceiveRule depositRule
def transferCheck := checkTransferRule transferRule

kernel_rfl deposit_check depositCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl receive_check receiveCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq
kernel_rfl transfer_check transferCheck true using
  selector_eq digest_eq SolidCore.Verify.VC.mkIdx_eq

end Certified.WETHSymbolic.SourceProof
