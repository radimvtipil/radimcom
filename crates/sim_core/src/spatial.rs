use crate::fixed::Vec2Fx;

/// Zero-allocation flat spatial hash grid (CSR layout) rebuilt once per simulation tick.
///
/// Guarantees deterministic neighbor iteration order (ascending entity index) and is
/// immutable (`Sync`) during parallel read-only simulation phases.
#[derive(Clone, Debug)]
pub struct SpatialGrid {
    cell_size: i64,
    cols: usize,
    rows: usize,
    cell_starts: Vec<u32>,
    cell_counts: Vec<u32>,
    write_cursors: Vec<u32>,
    entries: Vec<u32>,
}

impl SpatialGrid {
    pub fn new(map_width: i64, map_height: i64, cell_size: i64) -> Self {
        assert!(cell_size > 0);
        let cols = ((map_width + cell_size - 1) / cell_size).max(1) as usize;
        let rows = ((map_height + cell_size - 1) / cell_size).max(1) as usize;
        let total = cols * rows;
        Self {
            cell_size,
            cols,
            rows,
            cell_starts: vec![0; total + 1],
            cell_counts: vec![0; total],
            write_cursors: vec![0; total],
            entries: Vec::new(),
        }
    }

    #[inline]
    fn cell_coords(&self, pos: Vec2Fx) -> (usize, usize) {
        let cx = (pos.x.floor_int() / self.cell_size).clamp(0, (self.cols - 1) as i64) as usize;
        let cz = (pos.z.floor_int() / self.cell_size).clamp(0, (self.rows - 1) as i64) as usize;
        (cx, cz)
    }

    #[inline]
    fn cell_index(&self, cx: usize, cz: usize) -> usize {
        cz * self.cols + cx
    }

    /// Rebuild grid from unit positions in O(N + Cells) with zero heap allocations after warmup.
    pub fn rebuild(&mut self, positions: &[Vec2Fx]) {
        self.cell_counts.fill(0);
        for &pos in positions {
            let (cx, cz) = self.cell_coords(pos);
            let c = self.cell_index(cx, cz);
            self.cell_counts[c] += 1;
        }

        let mut offset = 0u32;
        for c in 0..self.cell_counts.len() {
            self.cell_starts[c] = offset;
            self.write_cursors[c] = offset;
            offset += self.cell_counts[c];
        }
        self.cell_starts[self.cell_counts.len()] = offset;

        self.entries.resize(positions.len(), 0);
        for (idx, &pos) in positions.iter().enumerate() {
            let (cx, cz) = self.cell_coords(pos);
            let c = self.cell_index(cx, cz);
            let write_at = self.write_cursors[c] as usize;
            self.entries[write_at] = idx as u32;
            self.write_cursors[c] += 1;
        }
    }

    /// Visit all entity indices inside cells overlapping the AABB `(pos - radius, pos + radius)`.
    #[inline]
    pub fn query_neighbors(&self, pos: Vec2Fx, radius_m: i64, mut f: impl FnMut(usize)) {
        let min_x = ((pos.x.floor_int() - radius_m) / self.cell_size).clamp(0, (self.cols - 1) as i64) as usize;
        let max_x = ((pos.x.floor_int() + radius_m) / self.cell_size).clamp(0, (self.cols - 1) as i64) as usize;
        let min_z = ((pos.z.floor_int() - radius_m) / self.cell_size).clamp(0, (self.rows - 1) as i64) as usize;
        let max_z = ((pos.z.floor_int() + radius_m) / self.cell_size).clamp(0, (self.rows - 1) as i64) as usize;

        for cz in min_z..=max_z {
            let row_offset = cz * self.cols;
            for cx in min_x..=max_x {
                let c = row_offset + cx;
                let start = self.cell_starts[c] as usize;
                let end = self.cell_starts[c + 1] as usize;
                for &entity_idx in &self.entries[start..end] {
                    f(entity_idx as usize);
                }
            }
        }
    }
}
