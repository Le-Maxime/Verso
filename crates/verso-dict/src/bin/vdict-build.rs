//! Builds dictionary packs listed in `dist/dictionaries/packs.toml`.
//!
//! ```text
//! vdict-build --packs packs.toml --id en-wiktionary [--id en-wiktionary-compact …] --input data.jsonl.gz --out DIR
//! vdict-build --packs packs.toml --list
//! ```
//!
//! Packs built together share their source and one pass over it (Wiktextract
//! only; other sources build one pack at a time). `--input` reads gzip when
//! the name ends in `.gz`, and `-` (the default) reads stdin; for GCIDE it is
//! the unpacked release folder. `--list` prints `id<TAB>format<TAB>source<TAB>url` per pack.
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs::File,
    io::{self, BufRead, BufReader},
    path::{Path, PathBuf},
    time::Instant,
};
use verso_dict::build::{
    catalog::Catalog,
    cedict, gcide,
    kaikki::{self, Filter},
    moby, pack, wordnet,
    writer::CHUNK,
};

const USAGE: &str =
    "usage: vdict-build --packs PACKS.toml --id ID [--id ID…] [--input FILE|DIR|-] --out DIR [--chunk BYTES]
       vdict-build --packs PACKS.toml --list";

fn main() {
    if let Err(e) = run() {
        eprintln!("vdict-build: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    let mut packs = None;
    let mut ids = Vec::new();
    let mut input = String::from("-");
    let mut out = None;
    let mut chunk = CHUNK;
    let mut list = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value\n{USAGE}"));
        match arg.as_str() {
            "--packs" => packs = Some(PathBuf::from(value()?)),
            "--id" => ids.push(value()?),
            "--input" => input = value()?,
            "--out" => out = Some(PathBuf::from(value()?)),
            "--chunk" => chunk = value()?.parse().context("--chunk needs a number")?,
            "--list" => list = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(());
            }
            other => bail!("Unknown argument {other:?}\n{USAGE}"),
        }
    }
    let catalog = Catalog::read(&packs.with_context(|| format!("--packs is required\n{USAGE}"))?)?;
    if list {
        for p in &catalog.packs {
            println!("{}\t{}\t{}\t{}", p.id, catalog.source(p).format, p.source, catalog.url(p));
        }
        return Ok(());
    }
    let out = out.with_context(|| format!("--out is required\n{USAGE}"))?;
    ensure!(!ids.is_empty(), "give at least one --id\n{USAGE}");
    let specs = ids.iter().map(|id| catalog.pack(id)).collect::<Result<Vec<_>>>()?;
    let url = catalog.url(specs[0]);
    ensure!(specs.iter().all(|p| catalog.url(p) == url), "packs built together must share one source");
    let format = catalog.source(specs[0]).format.as_str();
    ensure!(format == "kaikki" || specs.len() == 1, "build {format} packs one at a time");

    let started = Instant::now();
    let open = || -> Result<Box<dyn BufRead>> {
        Ok(if input == "-" {
            Box::new(io::stdin().lock())
        } else {
            let file = File::open(&input).with_context(|| format!("opening {input}"))?;
            if input.ends_with(".gz") {
                Box::new(BufReader::with_capacity(1 << 20, flate2::read::MultiGzDecoder::new(file)))
            } else {
                Box::new(BufReader::with_capacity(1 << 20, file))
            }
        })
    };
    let dictionaries = match format {
        "kaikki" => {
            let filters: Vec<Filter> =
                specs.iter().map(|p| Filter { lang: p.lang.clone(), compact: p.variant == "compact" }).collect();
            kaikki::read(open()?, &filters)?
        }
        "wordnet" => vec![wordnet::read(open()?)?],
        "moby" => vec![moby::read(open()?)?],
        "cedict" => vec![cedict::read(open()?)?],
        "gcide" => vec![gcide::read(Path::new(&input))?],
        other => bail!("no converter for {other:?} sources"),
    };
    println!("Read {input} in {:.1} s", started.elapsed().as_secs_f64());
    std::fs::create_dir_all(&out)?;
    for (spec, dict) in specs.into_iter().zip(dictionaries) {
        let (words, forms) = (dict.articles.len(), dict.synonyms.len());
        let entry = pack::build(&catalog, spec, dict, &out, chunk).with_context(|| format!("building {}", spec.id))?;
        println!(
            "{}: {words} words, {forms} forms, {:.1} MB download, {:.1} MB unpacked -> {}",
            spec.id,
            entry.download.unwrap_or(0) as f64 / 1e6,
            entry.unpacked as f64 / 1e6,
            out.join(entry.archive.as_deref().unwrap_or_default()).display()
        );
    }
    Ok(())
}
