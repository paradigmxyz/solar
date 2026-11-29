import EntryCertificate

namespace EntryCertificate

/-- The published statement of the composed certificate, fixed apart from its proof. -/
def Statement : Prop := type_of% @source_to_bytecode

theorem certificate : Statement := source_to_bytecode

#print axioms certificate

end EntryCertificate
