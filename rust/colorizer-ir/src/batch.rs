use crate::{ColorizerError, ColorizerResult};
use serde::{Deserialize, Serialize};

pub const DEFAULT_SHARD_COUNT: usize = 2;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shard {
    pub index: usize,
    pub first_page: usize,
    pub page_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BatchPlan {
    #[serde(default)]
    pub shards: Vec<Shard>,
    #[serde(default)]
    pub diagnostic: Option<String>,
}
impl BatchPlan {
    pub fn for_pages(page_count: usize, requested: Option<usize>) -> ColorizerResult<Self> {
        let wanted = requested.unwrap_or(DEFAULT_SHARD_COUNT);
        if page_count == 0 || wanted == 0 {
            return Err(ColorizerError::Validation(
                "page and shard counts must be positive".into(),
            ));
        }
        let count = wanted.min(page_count);
        let diagnostic = (count < wanted).then(|| {
            format!("shard count reduced from {wanted} to {count} for {page_count} pages")
        });
        let mut start = 0;
        let shards = (0..count)
            .map(|index| {
                let page_count = page_count / count + usize::from(index < page_count % count);
                let row = Shard {
                    index,
                    first_page: start,
                    page_count,
                };
                start += page_count;
                row
            })
            .collect();
        Ok(Self { shards, diagnostic })
    }
    pub fn book_parallelism(parallelism: usize, book_count: usize) -> usize {
        parallelism.min(4).min(book_count)
    }
}
