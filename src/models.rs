use serde::{Deserialize, Serialize, Serializer};
use time::OffsetDateTime;
use uuid::Uuid;

/// Serialize OffsetDateTime as an RFC3339 string (API clients expect strings, not arrays).
pub fn serialize_rfc3339<S>(v: &OffsetDateTime, s: S) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    let txt = v
        .format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default();
    s.serialize_str(&txt)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct User {
    pub id: Uuid,
    pub oidc_sub: String,
    pub email: String,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
    pub is_admin: bool,
    pub can_impersonate: bool,
    pub mark_read_on_open: bool,
    #[serde(serialize_with = "serialize_rfc3339")]
    pub created_at: OffsetDateTime,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
pub struct Folder {
    pub id: Uuid,
    pub owner_id: Uuid,
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub sort_order: i32,
    pub is_default: bool,
    pub parent_id: Option<Uuid>,
    pub is_pinned: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[allow(dead_code)]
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
    pub is_unread: bool,
    pub is_archived: bool,
    pub is_reading_list: bool,
    pub tags: Vec<String>,
    pub links: Vec<ItemLink>,
    #[serde(serialize_with = "serialize_rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(serialize_with = "serialize_rfc3339")]
    pub updated_at: OffsetDateTime,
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
    pub is_unread: Option<bool>,
    pub is_archived: Option<bool>,
    pub is_reading_list: Option<bool>,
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
    pub is_unread: Option<bool>,
    pub is_archived: Option<bool>,
    pub is_reading_list: Option<bool>,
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
    pub is_unread: Option<bool>,
    pub is_archived: Option<bool>,
    pub is_reading_list: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertFolderInput {
    pub name: String,
    pub color: Option<String>,
    pub icon: Option<String>,
    pub parent_id: Option<Uuid>,
}

fn deserialize_double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateFolderInput {
    pub name: Option<String>,
    pub color: Option<String>,
    pub icon: Option<String>,
    #[serde(default, deserialize_with = "deserialize_double_option")]
    pub parent_id: Option<Option<Uuid>>,
    pub is_pinned: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReorderFoldersInput {
    pub parent_id: Option<Uuid>,
    pub ids: Vec<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateMeInput {
    pub mark_read_on_open: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReadingListInput {
    pub item_ids: Vec<Uuid>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MoveItemsInput {
    pub item_ids: Vec<Uuid>,
    pub folder_id: Option<Uuid>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpsertTagInput {
    pub name: String,
    #[allow(dead_code)]
    pub color: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offset_datetime_serializes_as_string() {
        let v = time::OffsetDateTime::from_unix_timestamp(1_700_000_000).unwrap();
        let s = serde_json::to_string(&v).unwrap();
        // OffsetDateTime via the helper path used by Item fields:
        #[derive(Serialize)]
        struct Wrap {
            #[serde(serialize_with = "serialize_rfc3339")]
            at: OffsetDateTime,
        }
        let w = serde_json::to_string(&Wrap { at: v }).unwrap();
        assert!(w.contains("\"at\":\"2023-"));
        let _ = s;
    }
}
