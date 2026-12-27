//! Isolated Phase 1 benchmark: 100,000 SQLite/FTS5 catalog records + local 180s WAV prefill latency.
//! Never touches the user's application data directory.
use audio_atlas_lib::{
    audio_stream::BufferedAudio,
    catalog::{Catalog, Cursor, Query},
};
use rusqlite::{params, Connection};
use std::{
    fs,
    io::{BufWriter, Write},
    path::Path,
    time::Instant,
};

fn percentile(sorted_ms: &[f64], pct: f64) -> f64 {
    if sorted_ms.is_empty() {
        return 0.0;
    }
    let idx = ((sorted_ms.len() as f64 - 1.0) * pct).round() as usize;
    sorted_ms[idx.min(sorted_ms.len() - 1)]
}

/// Write a real 180-second stereo 44.1 kHz 16-bit PCM WAV (~31.75 MB) quickly.
fn write_long_stereo_wav(path: &Path, seconds: u32) -> std::io::Result<()> {
    let sample_rate = 44_100u32;
    let channels = 2u16;
    let bits_per_sample = 16u16;
    let frames = sample_rate * seconds;
    let data_bytes = frames * u32::from(channels) * 2;
    let riff_size = 36 + data_bytes;
    let byte_rate = sample_rate * u32::from(channels) * 2;
    let block_align = channels * 2;

    let mut out = BufWriter::with_capacity(256 * 1024, fs::File::create(path)?);
    out.write_all(b"RIFF")?;
    out.write_all(&riff_size.to_le_bytes())?;
    out.write_all(b"WAVEfmt ")?;
    out.write_all(&16u32.to_le_bytes())?;
    out.write_all(&1u16.to_le_bytes())?; // PCM
    out.write_all(&channels.to_le_bytes())?;
    out.write_all(&sample_rate.to_le_bytes())?;
    out.write_all(&byte_rate.to_le_bytes())?;
    out.write_all(&block_align.to_le_bytes())?;
    out.write_all(&bits_per_sample.to_le_bytes())?;
    out.write_all(b"data")?;
    out.write_all(&data_bytes.to_le_bytes())?;

    let mut chunk = [0u8; 4096];
    for (i, frame) in chunk.chunks_exact_mut(4).enumerate() {
        let s = ((i as i16).wrapping_mul(37)).to_le_bytes();
        frame[0..2].copy_from_slice(&s);
        frame[2..4].copy_from_slice(&s);
    }
    let mut remaining = data_bytes as usize;
    while remaining > 0 {
        let n = remaining.min(chunk.len());
        out.write_all(&chunk[..n])?;
        remaining -= n;
    }
    out.flush()
}

fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let total_records: usize = 100_000;
    let temp = tempfile::tempdir()?;
    let db_path = temp.path().join("bench-100k.sqlite");
    let catalog = Catalog::open(db_path.clone())?;

    let mut root_ids = Vec::new();
    for idx in 0..5 {
        let dir = temp.path().join(format!("pack_{idx}"));
        fs::create_dir(&dir)?;
        root_ids.push(catalog.add_root(&dir)?);
    }
    let collection = catalog.create_collection("Seleccion Live", None)?;

    let formats = ["WAV", "FLAC", "AIFF", "MP3", "OGG", "M4A"];
    let categories = [
        (
            "kick",
            "[\"kick\",\"analog\",\"punch\"]",
            "bombo seco para techno",
        ),
        (
            "snare",
            "[\"snare\",\"acoustic\",\"crisp\"]",
            "caja viva con sala",
        ),
        (
            "pad",
            "[\"pad\",\"atmosfera\",\"oscuro\"]",
            "textura larga envolvente",
        ),
        (
            "hat",
            "[\"hihat\",\"metal\",\"loop\"]",
            "charles cerrado rapido",
        ),
        (
            "bass",
            "[\"bass\",\"sub\",\"reese\"]",
            "grave profundo saturado",
        ),
        (
            "field",
            "[\"bosque\",\"lluvia\",\"ambiente\"]",
            "grabacion de campo",
        ),
    ];

    let seed_start = Instant::now();
    {
        let mut conn = Connection::open(&db_path)?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        let tx = conn.transaction()?;
        {
            let mut ins_file = tx.prepare(
                "INSERT INTO files (id,root_id,relative_path,name,size,mtime,format,codec,duration,sample_rate,channels,bit_depth,status) \
                 VALUES (?1,?2,?3,?4,?5,'1700000000',?6,'pcm_s16le',?7,44100,2,16,'ready')",
            )?;
            let mut ins_ann = tx.prepare(
                "INSERT INTO annotations (file_id,favorite,tags,notes,rating,status) VALUES (?1,?2,?3,?4,?5,'listened')",
            )?;
            let mut ins_fts = tx.prepare(
                "INSERT INTO search (file_id,name,path,tags,notes) VALUES (?1,?2,?3,?4,?5)",
            )?;
            let mut ins_col = tx.prepare(
                "INSERT INTO collection_items (collection_id,file_id,position) VALUES (?1,?2,?3)",
            )?;

            for i in 0..total_records {
                let id = format!("f-{i:06}");
                let root_id = &root_ids[i % root_ids.len()];
                let fmt = formats[i % formats.len()];
                let (stem, tags, notes) = categories[i % categories.len()];
                let name = format!("{stem}_{i:06}.{}", fmt.to_lowercase());
                let rel = format!("folder_{:02}/{name}", i % 40);
                let size = 250_000 + ((i % 500) as i64) * 1024;
                let duration = 0.5 + (i % 120) as f64 * 0.25;
                let fav = i % 10 == 0;
                let rating = (i % 6) as u8;

                ins_file.execute(params![id, root_id, rel, name, size, fmt, duration])?;
                ins_ann.execute(params![id, fav, tags, notes, rating])?;
                ins_fts.execute(params![id, name, rel, tags, notes])?;
                if i % 25 == 0 {
                    ins_col.execute(params![collection.id, id, (i / 25) as i64])?;
                }
            }
        }
        tx.commit()?;
        conn.execute_batch("PRAGMA optimize;")?;
    }
    let seed_secs = seed_start.elapsed().as_secs_f64();

    // Warm up SQLite page cache.
    let first_page = catalog.query(Query::default())?;
    assert_eq!(first_page.total, total_records as i64);
    let mid_cursor = Some(Cursor {
        name: "pad_050000.wav".into(),
        id: "f-050000".into(),
    });

    let queries: Vec<Query> = vec![
        Query {
            text: "kick analog".into(),
            ..Default::default()
        },
        Query {
            text: "atmosfera oscuro".into(),
            format: Some("WAV".into()),
            min_rating: Some(4),
            ..Default::default()
        },
        Query {
            text: "bosque lluvia".into(),
            favorites: true,
            ..Default::default()
        },
        Query {
            root_id: Some(root_ids[2].clone()),
            min_rating: Some(3),
            after: mid_cursor.clone(),
            ..Default::default()
        },
        Query {
            collection_id: Some(collection.id.clone()),
            text: "techno".into(),
            ..Default::default()
        },
        Query {
            format: Some("FLAC".into()),
            favorites: true,
            min_rating: Some(5),
            ..Default::default()
        },
        Query {
            text: "snare crisp".into(),
            after: first_page.next.clone(),
            ..Default::default()
        },
        Query {
            after: mid_cursor,
            ..Default::default()
        },
    ];

    let mut query_times_ms = Vec::with_capacity(200);
    for i in 0..200 {
        let spec = &queries[i % queries.len()];
        let q = Query {
            text: spec.text.clone(),
            root_id: spec.root_id.clone(),
            favorites: spec.favorites,
            format: spec.format.clone(),
            collection_id: spec.collection_id.clone(),
            min_rating: spec.min_rating,
            duplicates_only: false,
            after: spec.after.clone(),
        };
        let t0 = Instant::now();
        let res = catalog.query(q)?;
        let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(res.files.len() <= 100);
        query_times_ms.push(elapsed);
    }
    query_times_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());

    // Real 180s stereo WAV decoder + 1,024-frame FIFO prefill benchmark.
    let wav_path = temp.path().join("long_180s_stereo.wav");
    write_long_stereo_wav(&wav_path, 180)?;
    let _warmup = BufferedAudio::open(wav_path.clone(), 0.0, None)?;

    let mut wav_times_ms = Vec::with_capacity(30);
    for i in 0..30 {
        let seek_pos = if i % 2 == 0 { 0.0 } else { 90.0 };
        let t0 = Instant::now();
        let mut stream = BufferedAudio::open(wav_path.clone(), seek_pos, None)?;
        let first_sample = stream.next();
        let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(first_sample.is_some());
        wav_times_ms.push(elapsed);
    }
    wav_times_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());

    println!("=== Audio Atlas Phase 1 Benchmark (isolated temp catalog) ===");
    println!(
        "Seeded {} records + FTS5 + collection in {:.2}s",
        total_records, seed_secs
    );
    println!(
        "Warm SQLite + FTS5 queries (200 runs, 8 patterns): min={:.2}ms p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms (target p95 < 200ms)",
        query_times_ms[0],
        percentile(&query_times_ms, 0.50),
        percentile(&query_times_ms, 0.95),
        percentile(&query_times_ms, 0.99),
        query_times_ms[query_times_ms.len() - 1]
    );
    println!(
        "Local 180s stereo WAV BufferedAudio prefill (30 runs, 0s/90s): min={:.2}ms p50={:.2}ms p95={:.2}ms p99={:.2}ms max={:.2}ms (target p95 < 300ms)",
        wav_times_ms[0],
        percentile(&wav_times_ms, 0.50),
        percentile(&wav_times_ms, 0.95),
        percentile(&wav_times_ms, 0.99),
        wav_times_ms[wav_times_ms.len() - 1]
    );
    println!(
        "Note: 100k rows use synthetic metadata to measure SQLite/FTS5 index latency; WAV prefill uses a real 31.75 MB PCM WAV and excludes cold CoreAudio hardware wake time."
    );
    Ok(())
}
