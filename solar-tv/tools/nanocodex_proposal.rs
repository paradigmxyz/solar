//! One text-only generation through the local NanoCodex SDK.

use std::{
    env,
    error::Error,
    io::{self, Read as _},
};

use nanocode_backend_codex::{
    Model, OpenAi, Thinking,
    client::{auth::load_chatgpt_auth, transport::ResponsesTransport},
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args().skip(1);
    let model: Model = args.next().ok_or("missing model")?.parse()?;
    let auth = load_chatgpt_auth(args.next().ok_or("missing NanoCodex auth file")?)?;
    let mut prompt = String::new();
    io::stdin().read_to_string(&mut prompt)?;

    let client = OpenAi::builder(auth)
        .model(model)
        .thinking(Thinking::Medium)
        .transport(ResponsesTransport::Https)
        .store(false)
        .build()?;
    let mut session = client
        .instructions(
            "Propose a small compiler patch using the supplied compiler and validation evidence.",
        )
        .build()?;
    let response = nanocode_executor::Runtime::new()?
        .block_on(async { session.turn().create(prompt).await })?;
    eprintln!("NanoCodex response model: {:?}", response.reported_model());
    eprintln!("NanoCodex usage: {:?}", response.usage());
    println!("{}", response.output_text());
    Ok(())
}
