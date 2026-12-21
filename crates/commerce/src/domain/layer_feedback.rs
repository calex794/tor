//! Presentation-neutral public package feedback values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerComment {
    pub id: i64,
    pub author_name: String,
    pub body: String,
    pub can_delete: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerFeedback {
    pub rating_count: i64,
    pub average_rating: Option<f64>,
    pub viewer_rating: Option<i16>,
    pub can_post: bool,
    pub comments: Vec<LayerComment>,
}
