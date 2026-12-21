use crate::files::path;
use colorcore_rs::{
    COMPOSE_STRIP_BYTES_PER_PIXEL, ComposeBudget, SMOOTH_FIELD_WORKING_BYTES_PER_PIXEL,
};
use colorizer_gpu::{COMPOSE_TILE_BYTES_PER_PIXEL, MemoryBudget};
use colorizer_ir::{ColorizerError, ColorizerResult, Page, WorkRoot};
use std::{fs, io::ErrorKind, path::Path};

fn exceeded(stage: &str) -> ColorizerError {
    ColorizerError::BudgetExhausted(format!("compose {stage} exceeds --budget-mib"))
}

fn add(a: u64, b: u64, stage: &str) -> ColorizerResult<u64> {
    a.checked_add(b).ok_or_else(|| exceeded(stage))
}

fn mul(a: u64, b: u64, stage: &str) -> ColorizerResult<u64> {
    a.checked_mul(b).ok_or_else(|| exceeded(stage))
}

fn remaining(limit: u64, used: u64, stage: &str) -> ColorizerResult<u64> {
    limit.checked_sub(used).ok_or_else(|| exceeded(stage))
}

fn metadata_charge(file: &Path) -> ColorizerResult<u64> {
    match file.metadata() {
        // Covers encoded JSON, parsed records with spare capacity, and overlapping
        // copies while serializing project, dependencies, and transaction records.
        Ok(info) if info.is_file() => add(mul(info.len(), 16, "metadata")?, 4096, "metadata"),
        Ok(_) => Err(crate::files::invalid(
            "compose metadata must be a regular file",
        )),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(0),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn page_buffer_limit(
    root: &WorkRoot,
    budget_mib: u64,
    smooth: bool,
) -> ColorizerResult<u64> {
    let mut available = mul(budget_mib, 1 << 20, "memory budget")?;
    // Bounded I/O, hash buffers and bookkeeping while processing one page at a time.
    available = remaining(available, 64 << 10, "working metadata")?;
    for name in [
        "project.json",
        "project.intent.json",
        "artifacts.intent.json",
        "color-bible.json",
        "scene-context.json",
        "style-lock.json",
        "references/cast/registry.json",
        crate::cmd_palette::DEPENDENCIES,
    ] {
        available = remaining(available, metadata_charge(&path(root, name)?)?, "metadata")?;
    }
    if smooth {
        let entries = match fs::read_dir(path(root, "jobs")?) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(available),
            Err(error) => return Err(error.into()),
        };
        for entry in entries {
            let entry = entry?;
            available = remaining(available, 1024, "job index")?;
            if entry.path().extension().is_some_and(|ext| ext == "json") {
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| crate::files::invalid("invalid job metadata name"))?;
                available = remaining(
                    available,
                    metadata_charge(&path(root, format!("jobs/{name}"))?)?,
                    "metadata",
                )?;
            }
        }
    }
    Ok(available)
}

pub(super) fn active_mask_limit(
    root: &WorkRoot,
    page: &Page,
    available: u64,
) -> ColorizerResult<u64> {
    let id = &page.page_id;
    [
        format!("masks/{id}.json"),
        format!("masks/{id}.regions.json"),
    ]
    .into_iter()
    .try_fold(available, |limit, name| {
        remaining(
            limit,
            metadata_charge(&path(root, name)?)?,
            "active mask metadata",
        )
    })
}

pub(super) fn reserve_project_rows(available: u64, pages: usize) -> ColorizerResult<u64> {
    // Transaction snapshots, page-level proof records, and response entries live together.
    remaining(
        available,
        mul(pages as u64, 4096, "project rows")?,
        "project rows",
    )
}

pub(super) fn reserve_dependencies(
    available: u64,
    deps: &[colorizer_ir::PaletteDependency],
) -> ColorizerResult<u64> {
    let mut bytes = mul(
        deps.len() as u64,
        2 * size_of::<colorizer_ir::PaletteDependency>() as u64,
        "palette dependencies",
    )?;
    for dependency in deps {
        for len in [
            dependency.page_id.as_str().len(),
            dependency.region_id.as_str().len(),
            dependency.character_id.capacity(),
            dependency.state_id.capacity(),
        ] {
            bytes = add(
                bytes,
                mul(len as u64, 2, "palette dependencies")?,
                "palette dependencies",
            )?;
        }
    }
    remaining(available, bytes, "palette dependencies")
}

#[derive(Clone, Copy)]
pub(super) struct PageBuffers {
    limit: u64,
    pixels: u64,
    rgba: u64,
    masks: u64,
    layer: u64,
    width: u32,
}

impl PageBuffers {
    pub(super) fn new(limit: u64, page: &Page, smooth: bool) -> ColorizerResult<Self> {
        let pixels = u64::from(page.width) * u64::from(page.height);
        if pixels == 0 || pixels > 64 << 20 {
            return Err(exceeded("page dimensions"));
        }
        let rgba = pixels * if page.bit_depth > 8 { 8 } else { 4 };
        let plan = Self {
            limit,
            pixels,
            rgba,
            masks: pixels * 6,
            layer: pixels * 15,
            width: page.width,
        };
        plan.compute(false)?;
        plan.admit_field(smooth)?;
        let rgba_row = u64::from(page.width) * if page.bit_depth > 8 { 8 } else { 4 };
        // One converted row, three encoder scanlines, and the IDAT chunk buffer.
        remaining(limit, rgba + 4 * rgba_row + 4096, "PNG stream buffers")?;
        Ok(plan)
    }

    pub(super) fn admit_field(self, smooth: bool) -> ColorizerResult<()> {
        remaining(
            self.limit,
            self.masks + 16 * self.pixels,
            "source pixel conversion",
        )?;
        if smooth {
            let raw = self.pixels * SMOOTH_FIELD_WORKING_BYTES_PER_PIXEL as u64;
            remaining(
                self.limit,
                self.masks + 2 * self.rgba + self.layer + raw,
                "smooth field buffers",
            )?;
        }
        Ok(())
    }

    pub(super) fn mask_buffer_budget(self) -> ColorizerResult<u64> {
        remaining(self.limit, self.masks, "mask plane buffers")
    }

    pub(super) fn source_buffer_budget(self) -> ColorizerResult<u64> {
        remaining(self.limit, self.masks, "canonical source buffers")
    }

    pub(super) fn host_limit(self, resident: u64) -> ColorizerResult<u64> {
        remaining(
            self.limit,
            add(self.masks + self.rgba, resident, "host candidate")?,
            "host candidate",
        )
    }

    pub(super) fn admit_registration(self, width: u32, height: u32) -> ColorizerResult<()> {
        let pixels = mul(u64::from(width), u64::from(height), "candidate dimensions")?;
        // Host TIFF can decode to four float channels before canonical conversion.
        let conversion = mul(pixels, 24, "candidate pixel conversion")?;
        let registration = add(
            mul(pixels, 8, "candidate registration")?,
            self.rgba,
            "candidate registration",
        )?;
        self.host_limit(conversion.max(registration))?;
        Ok(())
    }

    pub(super) fn reserve_regions(
        self,
        count: usize,
        labels_path_len: usize,
    ) -> ColorizerResult<Self> {
        // Region lookup, correspondence maps, and local-tone window scratch.
        let paths = mul(2, labels_path_len as u64, "region indexes")?;
        let bytes_per_bin = add(512, paths, "region indexes")?;
        let bins = mul(count as u64, bytes_per_bin, "region indexes")?;
        let local = self.pixels.min(128 * 128) * (size_of::<usize>() as u64 + 1);
        Ok(Self {
            limit: remaining(
                self.limit,
                add(bins, local, "region indexes")?,
                "region indexes",
            )?,
            ..self
        })
    }

    pub(super) fn compute(self, gpu: bool) -> ColorizerResult<(ComposeBudget, MemoryBudget)> {
        let stage = "composition strips and tiles";
        let available = remaining(self.limit, self.masks + self.layer + 2 * self.rgba, stage)?;
        let min_row = u64::from(self.width) * COMPOSE_STRIP_BYTES_PER_PIXEL as u64;
        let min_tile = if gpu { COMPOSE_TILE_BYTES_PER_PIXEL } else { 0 };
        remaining(available, min_row + min_tile, stage)?;
        let share = if gpu {
            (available / 2).max(min_row)
        } else {
            available
        };
        let strip = share
            .min(available - min_tile)
            .min(ComposeBudget::default().max_working_bytes as u64);
        remaining(strip, min_row, stage)?;
        Ok((
            ComposeBudget {
                max_working_bytes: strip as usize,
            },
            MemoryBudget {
                bytes: available - strip,
            },
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composition_reserves_a_complete_cpu_row_and_a_gpu_tile() {
        let mut page = PageBuffers {
            limit: 600 + 1500 + 800 + 4800 + 64,
            pixels: 100,
            rgba: 400,
            masks: 600,
            layer: 1500,
            width: 100,
        };
        let (cpu, gpu) = page.compute(true).unwrap();
        assert_eq!(cpu.max_working_bytes, 4800);
        assert_eq!(gpu.bytes, COMPOSE_TILE_BYTES_PER_PIXEL);
        page.limit -= 1;
        assert!(matches!(
            page.compute(true),
            Err(ColorizerError::BudgetExhausted(_))
        ));
        assert!(page.compute(false).is_ok());
        assert!(matches!(
            page.host_limit(u64::MAX),
            Err(ColorizerError::BudgetExhausted(_))
        ));
    }
}
