use std::{env, fs::File, io::BufWriter, io::Write as _};

use bazel_graph::{BazelGraph, Cx2Options, ImportOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [input, output] = args.as_slice() else {
        return Err("usage: convert <input.pb> <output.cx2>".into());
    };

    let report = BazelGraph::from_proto_file(input, &ImportOptions::default())?;
    let mut output = BufWriter::new(File::create(output)?);
    report
        .graph
        .write_cx2(&mut output, &Cx2Options::default())?;
    output.flush()?;
    Ok(())
}
