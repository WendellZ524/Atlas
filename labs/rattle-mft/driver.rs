// This file is appended to the extracted production module by bench.py.
// Only trusted synthetic FILE fixtures from fixtures.py are accepted.
use std::hint::black_box;
use std::io::Read;
use std::time::Instant;

const FILE_BYTES: usize = 1024;
const ROW_BYTES: usize = FILE_BYTES + 16;
const TABLE_ID: u64 = 1 << 48;

fn emit(result: &Result<Option<record::Record>, String>, runs: &[record::Run]) {
    match result {
        Err(e) => print!("ERR {}", e),
        Ok(None) => print!("SKIP"),
        Ok(Some(r)) => {
            print!(
                "OK {} {} {} {} {} {}",
                r.id,
                r.base,
                r.directory as u8,
                r.reparse as u8,
                r.size.unwrap_or(u64::MAX),
                r.has_dos_name as u8
            );
            for name in &r.names {
                print!(" N{}", name.parent);
                for c in &name.text {
                    print!(",{}", c);
                }
            }
        }
    }
    for run in runs {
        print!(" R{},{},{}", run.vcn, run.lcn, run.count);
    }
    println!();
}

fn main() {
    let mut args = std::env::args().skip(1);
    let rows = args.next().unwrap().parse::<usize>().unwrap();
    let passes = args.next().unwrap().parse::<usize>().unwrap();
    assert!(rows > 0 && rows <= 65_536 && passes <= 1_024);
    let mut bytes = vec![0u8; ROW_BYTES * rows];
    std::io::stdin().read_exact(&mut bytes).unwrap();

    let mut buffer = [0u8; FILE_BYTES];
    let mut runs = Vec::new();
    let mut named = 0usize;
    let mut extents = 0usize;
    let mut valid = 0usize;

    let mut fingerprint = 0u64;
    let clock = Instant::now();
    for _ in 0..passes.max(1) {
        for row in bytes.chunks_exact(ROW_BYTES) {
            let slot = u64::from_le_bytes(row[..8].try_into().unwrap());
            let clusters = u64::from_le_bytes(row[8..16].try_into().unwrap());
            // FILE update sequence restoration mutates the input. Each visit
            // needs the original sector tails, even on the second pass.
            buffer.copy_from_slice(&row[16..]);
            runs.clear();
            let result = black_box(record::parse(
                &mut buffer,
                slot,
                512,
                1,
                clusters,
                Some(TABLE_ID),
                &mut runs,
            ));
            black_box(runs.as_slice());
            if passes == 0 {
                emit(&result, &runs);
            } else {
                let record = result.unwrap().unwrap();
                // Every decoded code unit and extent must affect the timed output.
                let mut h = record.id ^ record.base ^ record.size.unwrap_or(u64::MAX);
                for name in &record.names {
                    h = h.rotate_left(3) ^ name.parent;
                    for c in &name.text {
                        h = h.rotate_left(3) ^ u64::from(*c);
                    }
                }
                for run in &runs {
                    h = h.rotate_left(3) ^ run.vcn;
                    h = h.rotate_left(3) ^ run.lcn;
                    h = h.rotate_left(3) ^ run.count;
                }
                fingerprint = fingerprint.wrapping_add(h);
                named += record.names.len();
                extents += runs.len();
                valid += 1;
            }
        }
    }
    let nanos = clock.elapsed().as_nanos();
    if passes != 0 {
        println!("{} {} {} {} {}", valid, named, extents, fingerprint, nanos);
    }
}
