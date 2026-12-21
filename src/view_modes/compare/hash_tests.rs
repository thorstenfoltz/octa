use super::*;
use octa::data::{CellValue, ColumnInfo};

/// `10` and `10.0` give one digest where both sides are number columns.
#[test]
fn a_number_hashes_by_its_value() {
    let one = |cell: CellValue| {
        let mut t = DataTable::empty();
        t.columns = vec![ColumnInfo {
            name: "v".into(),
            data_type: "Float64".into(),
        }];
        t.rows = vec![vec![cell]];
        t
    };
    let (whole, float) = (one(CellValue::Int(10)), one(CellValue::Float(10.0)));
    for cols in [&[][..], &[0][..]] {
        assert_eq!(
            hash_row(&whole, 0, cols, &[true]),
            hash_row(&float, 0, cols, &[true])
        );
        assert_ne!(
            hash_row(&whole, 0, cols, &[false]),
            hash_row(&float, 0, cols, &[false])
        );
    }
}
