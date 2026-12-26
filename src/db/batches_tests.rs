use super::*;

fn col() -> Vec<ColumnInfo> {
    vec![ColumnInfo {
        name: "n".into(),
        data_type: "Int64".into(),
    }]
}

/// A reader that gets `pages` from its server, as a connector does.
fn read(pages: &[usize], cap: usize, size: usize, sink: Sink<'_>) -> Result<usize> {
    let mut b = Batches::new(cap, size, sink);
    b.columns = col();
    let (mut next, mut pages_read) = (0i64, 0);
    for &page in pages {
        if b.done() {
            break;
        }
        pages_read += 1;
        for _ in 0..page {
            b.rows.push(vec![CellValue::Int(next)]);
            next += 1;
        }
        b.settle()?;
    }
    b.finish()?;
    Ok(pages_read)
}

fn numbers(t: &DataTable) -> Vec<i64> {
    t.rows
        .iter()
        .map(|r| match r[0] {
            CellValue::Int(n) => n,
            _ => unreachable!(),
        })
        .collect()
}

#[test]
fn every_row_arrives_once_in_batches_of_the_asked_size() {
    let mut got = Vec::new();
    every_batch(
        4,
        &mut |t| {
            got.push(numbers(&t));
            Ok(())
        },
        |cap, size, sink| read(&[3, 3, 5], cap, size, sink).map(|_| ()),
    )
    .unwrap();
    assert_eq!(got, [vec![0, 1, 2, 3], vec![4, 5, 6, 7], vec![8, 9, 10]]);
}

#[test]
fn a_result_without_rows_sends_nothing_but_query_keeps_its_columns() {
    let mut calls = 0;
    every_batch(
        4,
        &mut |_| {
            calls += 1;
            Ok(())
        },
        |cap, size, sink| read(&[0], cap, size, sink).map(|_| ()),
    )
    .unwrap();
    assert_eq!(calls, 0);
    let t = one_table(10, |cap, size, sink| {
        read(&[0], cap, size, sink).map(|_| ())
    })
    .unwrap();
    assert_eq!((t.columns.len(), t.row_count()), (1, 0));
}

#[test]
fn query_stops_reading_at_the_cap() {
    let mut pages = 0;
    let t = one_table(5, |cap, size, sink| {
        pages = read(&[3, 3, 3, 3], cap, size, sink)?;
        Ok(())
    })
    .unwrap();
    assert_eq!(numbers(&t), [0, 1, 2, 3, 4]);
    assert_eq!(pages, 2, "the third page is never asked for");
}

#[test]
fn a_sink_that_fails_stops_the_read() {
    let mut calls = 0;
    let r = every_batch(
        2,
        &mut |_| {
            calls += 1;
            anyhow::bail!("disk full")
        },
        |cap, size, sink| read(&[5, 5], cap, size, sink).map(|_| ()),
    );
    assert_eq!(format!("{:#}", r.unwrap_err()), "disk full");
    assert_eq!(calls, 1);
}
