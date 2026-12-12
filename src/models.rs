use serde::{Deserialize, Serialize};
use uuid::Uuid;
use chrono::{DateTime, Utc};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: Uuid,
    pub oidc_sub: String,
    pub email: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub is_admin: bool,
    pub can_impersonate: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Folder {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Tag {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemLink {
    pub id: Uuid,
    pub item_id: Uuid,
    pub url: String,
    pub label: Option<String>,
    pub icon: Option<String>,
    pub tags: Vec<String>,
    pub sort_order: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: Uuid,
    pub folder_id: Option<Uuid>,
    pub folder_name: Option<String>,
    pub title: String,
    pub description: Option<String>,
    pub icon: String,
    pub color: String,
    #[serde(rename = "type")]
    pub type_: String,
    pub is_favorite: bool,
    pub tags: Vec<String>,
    pub links: Vec<ItemLink>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateLinkInput {
    pub url: String,
    pub label: Option<String>,
    pub icon: Option<String>,
    pub tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateItemInput {
    pub title: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub color: Option<String>,
    pub folder_id: Option<Uuid>,
    pub folder_name: Option<String>,
    pub tags: Option<Vec<String>>,
    pub links: Option<Vec<CreateLinkInput>>,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QuickCreateInput {
    pub url: String,
    pub title: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub color: Option<String>,
    pub folder_id: Option<Uuid>,
    pub folder_name: Option<String>,
    pub tags: Option<Vec<String>>,
    pub link_label: Option<String>,
    pub link_icon: Option<String>,
    pub link_tags: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateItemInput {
    pub title: Option<String>,
    pub description: Option<String>,
    pub icon: Option<String>,
    #[serde(rename = "type")]
    pub type_: Option<String>,
    pub color: Option<String>,
    pub folder_id: Option<Uuid>,
    pub folder_name: Option<String>,
    pub tags: Option<Vec<String>>,
    pub is_favorite: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertFolderInput {
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertTagInput {
    pub name: String,
    pub color: Option<String>,
}
