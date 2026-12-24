//! The person's way to change items: everything the window's tools do ends here.
use super::Board;
use anyhow::Result;
use refdesk_core::Edit;

impl Board {
    /// Apply an edit to the items as they are now, as one undo step, and return
    /// the ids of added items.
    pub fn apply_edit(&mut self, edit: Edit) -> Result<Vec<u64>> {
        let next = self.doc.next;
        let mut ids = vec![];
        self.change(|items| {
            ids = edit.apply(items, next)?;
            Ok(())
        })?;
        Ok(ids)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use refdesk_core::{Change, Item, Shape};

    fn note(id: u64, x: f64) -> Item {
        let shape = Shape::Note {
            text: "a".into(),
            min_height: None,
        };
        Item::new(id, shape, [x, 0., 100., 50.], "#ffe4a1", 16.)
    }
    fn xs(board: &Board) -> Vec<f64> {
        board.doc.items.iter().map(|i| i.bounds[0]).collect()
    }
    fn open() -> (Board, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let mut board = Board::open(dir.path().to_owned()).unwrap();
        let add = Edit::Add(vec![note(9, 0.), note(9, 200.), note(9, 400.)]);
        assert_eq!(board.apply_edit(add).unwrap(), [1, 2, 3]);
        (board, dir)
    }
    fn move_all(dx: f64) -> Edit {
        Edit::Change([1, 2, 3, 99].map(|id| (id, Change::Move([dx, 0.]))).into())
    }

    #[test]
    fn added_items_get_new_ids_and_an_edit_is_one_undo_step() {
        let (mut board, _dir) = open();
        board.apply_edit(move_all(10.)).unwrap();
        assert_eq!(xs(&board), [10., 210., 410.]);
        board.history(false).unwrap();
        assert_eq!(xs(&board), [0., 200., 400.]);
        board.apply_edit(Edit::Remove(vec![3, 99])).unwrap();
        assert_eq!(board.apply_edit(Edit::Add(vec![note(1, 0.)])).unwrap(), [4]);
    }

    #[test]
    fn an_item_gives_its_place_to_its_parts() {
        let (mut board, _dir) = open();
        let parts = vec![note(9, 10.), note(9, 20.), note(9, 30.)];
        let edit = Edit::Replace(vec![(2, parts), (3, vec![]), (99, vec![note(9, 0.)])]);
        assert_eq!(board.apply_edit(edit).unwrap(), [4, 5]);
        assert_eq!(xs(&board), [0., 10., 20., 30.]);
        let ids: Vec<u64> = board.doc.items.iter().map(|i| i.id).collect();
        assert_eq!(ids, [1, 2, 4, 5]);
        board.history(false).unwrap();
        assert_eq!(xs(&board), [0., 200., 400.]);
        assert_eq!(board.apply_edit(Edit::Add(vec![note(9, 0.)])).unwrap(), [6]);
    }

    #[test]
    fn missing_locked_and_hidden_items_are_left_alone() {
        let (mut board, _dir) = open();
        board
            .change(|items| {
                items[1].locked = true;
                items[2].hidden = true;
                Ok(())
            })
            .unwrap();
        board.apply_edit(move_all(10.)).unwrap();
        assert_eq!(xs(&board), [10., 200., 400.]);
        board.apply_edit(Edit::Remove(vec![1, 2, 3])).unwrap();
        assert_eq!(xs(&board), [200., 400.]);

        // A hidden member goes along with its group.
        board
            .change(|items| {
                items[0].locked = false;
                items.iter_mut().for_each(|i| i.group = Some(50));
                Ok(())
            })
            .unwrap();
        board.apply_edit(move_all(10.)).unwrap();
        assert_eq!(xs(&board), [210., 410.]);
    }

    #[test]
    fn nothing_moves_past_the_limits_and_no_change_is_no_step() {
        let (mut board, _dir) = open();
        let revision = board.doc.revision;
        board.apply_edit(move_all(1e7 - 100.)).unwrap();
        board.apply_edit(move_all(0.)).unwrap();
        board.apply_edit(Edit::Remove(vec![99])).unwrap();
        assert_eq!(board.doc.revision, revision);
        assert_eq!(xs(&board), [0., 200., 400.]);
    }
}
