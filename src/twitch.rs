use serde::{Deserialize, Serialize};
use std::time::Duration;

const TWITCH_GQL_URL: &str = "https://gql.twitch.tv/gql";
pub const TWITCH_PUBLIC_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";

#[derive(Debug, Clone, Default)]
pub struct ChannelInfo {
    #[allow(dead_code)] // asserted by tests; display_name is used by the UI
    pub login: String,
    pub display_name: String,
    pub title: String,
    pub game: String,
    /// Canonical Twitch game id, when the stream is live in a category.
    pub game_id: String,
    pub avatar_url: String,
    pub viewers_count: u64,
    pub live: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct TopChannel {
    pub login: String,
    pub display_name: String,
    pub title: String,
    pub game: String,
    pub game_id: String,
    pub viewers_count: u64,
    pub preview_url: String,
    pub avatar_url: String,
}

/// Rewrites the `-WxH` size suffix of a Twitch preview URL so one listing can
/// serve crisp, slot-sized images (hero 800×450, grid/up-next 480×270) instead
/// of upscaling a single small thumbnail everywhere.
pub fn preview_at(url: &str, width: u32, height: u32) -> String {
    let url = url.trim();
    if url.is_empty() {
        return String::new();
    }
    let (stem, ext) = match url.rfind('.') {
        Some(dot) => (&url[..dot], &url[dot..]),
        None => return url.to_string(),
    };
    let Some(dash) = stem.rfind('-') else {
        return url.to_string();
    };
    let suffix = &stem[dash + 1..];
    let Some((w, h)) = suffix.split_once('x') else {
        return url.to_string();
    };
    if w.is_empty()
        || h.is_empty()
        || !w.bytes().all(|b| b.is_ascii_digit())
        || !h.bytes().all(|b| b.is_ascii_digit())
    {
        return url.to_string();
    }
    format!("{}-{width}x{height}{ext}", &stem[..dash])
}

/// Best-effort 3:4 box art URL when only a category id is known. Categories
/// whose art lives under an `_IGDB` path will 404 and fall back to the monogram
/// tile, which is why the directory-supplied `box_art_url` is preferred.
pub fn box_art_for_id(game_id: &str) -> String {
    let game_id = game_id.trim();
    if game_id.is_empty() {
        String::new()
    } else {
        format!("https://static-cdn.jtvnw.net/ttv-boxart/{game_id}-285x380.jpg")
    }
}

/// A live Twitch category (game) shown on the home screen and category pages.
#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct Category {
    pub id: String,
    pub name: String,
    pub slug: String,
    pub box_art_url: String,
    pub viewers_count: u64,
}

/// One directory snapshot: live channels and top categories.
#[derive(Debug, Clone, Default)]
pub struct DirectoryData {
    pub channels: Vec<TopChannel>,
    pub categories: Vec<Category>,
}

#[derive(Debug, Deserialize)]
struct GqlResponse {
    data: Option<GqlData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Debug, Deserialize)]
struct GqlError {
    message: String,
}

#[derive(Debug, Deserialize, Default)]
struct GqlData {
    streams: Option<GqlStreams>,
}

#[derive(Debug, Deserialize)]
struct GqlUserResponse {
    data: Option<GqlUserData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Debug, Deserialize)]
struct GqlUserData {
    user: Option<GqlUser>,
}

#[derive(Debug, Deserialize)]
struct GqlUser {
    id: String,
}

#[derive(Debug, Deserialize)]
struct GqlInfoResponse {
    data: Option<GqlInfoData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Debug, Deserialize)]
struct GqlInfoData {
    user: Option<GqlInfoUser>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlInfoUser {
    login: String,
    display_name: Option<String>,
    #[serde(rename = "profileImageURL")]
    profile_image_url: Option<String>,
    stream: Option<GqlInfoStream>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlInfoStream {
    title: Option<String>,
    viewers_count: Option<u64>,
    game: Option<GqlGame>,
}

#[derive(Debug, Deserialize)]
struct GqlStreams {
    edges: Vec<GqlEdge>,
}

#[derive(Debug, Deserialize)]
struct GqlEdge {
    node: Option<GqlStreamNode>,
}

#[derive(Debug, Deserialize)]
struct GqlDirectoryResponse {
    data: Option<GqlDirectoryData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Debug, Deserialize)]
struct GqlDirectoryData {
    streams: Option<GqlStreams>,
    games: Option<GqlGames>,
}

#[derive(Debug, Deserialize)]
struct GqlGames {
    edges: Vec<GqlGameEdge>,
}

#[derive(Debug, Deserialize)]
struct GqlGameEdge {
    node: Option<GqlGameNode>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlGameNode {
    id: Option<String>,
    name: Option<String>,
    #[allow(dead_code)]
    display_name: Option<String>,
    slug: Option<String>,
    viewers_count: Option<u64>,
    #[serde(rename = "boxArtURL")]
    box_art_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GqlCategoryResponse {
    data: Option<GqlCategoryData>,
    errors: Option<Vec<GqlError>>,
}

#[derive(Debug, Deserialize)]
struct GqlCategoryData {
    game: Option<GqlCategoryGame>,
}

#[derive(Debug, Deserialize)]
struct GqlCategoryGame {
    streams: Option<GqlStreams>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlStreamNode {
    broadcaster: Option<GqlBroadcaster>,
    title: Option<String>,
    viewers_count: Option<u64>,
    game: Option<GqlGame>,
    #[serde(rename = "previewImageURL")]
    preview_image_url: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlBroadcaster {
    login: String,
    display_name: Option<String>,
    #[serde(rename = "profileImageURL")]
    profile_image_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct GqlGame {
    id: Option<String>,
    name: Option<String>,
}

/// Normalizes user channel input (name, `@name`, or `twitch.tv/name`) into a valid lowercase Twitch login.
pub fn sanitize_channel(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Please enter a Twitch channel name.".to_string());
    }

    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);

    let after_host = if let Some(rest) = without_scheme
        .strip_prefix("www.twitch.tv/")
        .or_else(|| without_scheme.strip_prefix("twitch.tv/"))
        .or_else(|| without_scheme.strip_prefix("m.twitch.tv/"))
    {
        rest
    } else {
        without_scheme
    };

    let candidate = after_host
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .trim_start_matches('@')
        .to_ascii_lowercase();

    if candidate.is_empty() || candidate.len() > 25 {
        return Err("Channel name must be 1 to 25 characters.".to_string());
    }

    if !candidate
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_')
    {
        return Err("Channel name may only contain letters, numbers, and underscores.".to_string());
    }

    Ok(candidate)
}

/// Fetches the top live Twitch channels and top live categories in one public
/// web GraphQL request.
pub async fn fetch_directory(
    client: &reqwest::Client,
    streams_limit: usize,
    categories_limit: usize,
) -> Result<DirectoryData, String> {
    // QA-only simulator for the Home empty / error panels.
    if let Ok(mode) = std::env::var("TWITCHY_SIM_HOME") {
        match mode.trim() {
            "empty" => return Ok(DirectoryData::default()),
            "error" => {
                return Err(
                    "Could not reach the Twitch directory. Check your connection and try again."
                        .to_string(),
                );
            }
            _ => {}
        }
    }
    // Twitch's public web GraphQL endpoint caps the top-level stream list at
    // 30 and silently returns an empty games list when `tags` is supplied, so
    // the query below deliberately asks for neither.
    let streams_limit = streams_limit.clamp(1, 30);
    let categories_limit = categories_limit.clamp(1, 30);
    let query = format!(
        "query Directory {{ \
         streams(first: {streams_limit}) {{ edges {{ node {{ broadcaster {{ login displayName profileImageURL(width: 150) }} title viewersCount game {{ id name }} previewImageURL(width: 480, height: 270) }} }} }} \
         games(first: {categories_limit}, options: {{ sort: VIEWER_COUNT }}) {{ edges {{ node {{ id name slug viewersCount boxArtURL(width: 285, height: 380) }} }} }} \
         }}"
    );

    let body = post_gql(client, &serde_json::json!({ "query": query }), "directory").await?;
    parse_gql_directory(&body)
}

/// Fetches the live channels currently streaming in one category.
///
/// `game_id` is the canonical Twitch category ID returned by
/// [`fetch_directory`]; when it is empty the display name is used as a
/// fallback selector. Cursor pagination is blocked by Twitch for anonymous
/// clients, so a single page of up to 50 channels is requested.
pub async fn fetch_category_channels(
    client: &reqwest::Client,
    game_id: &str,
    game_name: &str,
    limit: usize,
) -> Result<Vec<TopChannel>, String> {
    // QA-only simulator for the Category empty / error panels.
    if let Ok(mode) = std::env::var("TWITCHY_SIM_CATEGORY") {
        match mode.trim() {
            "empty" => return Ok(Vec::new()),
            "error" => {
                return Err(
                    "Could not load channels for this category. Check your connection and try again."
                        .to_string(),
                );
            }
            _ => {}
        }
    }
    let limit = limit.clamp(1, 50);
    let payload = if !game_id.trim().is_empty() {
        let query = "query CategoryStreams($gameId: ID!, $first: Int!) { \
            game(id: $gameId) { \
                streams(first: $first) { edges { node { broadcaster { login displayName profileImageURL(width: 150) } title viewersCount game { id name } previewImageURL(width: 480, height: 270) } } } \
            } \
        }";
        serde_json::json!({
            "operationName": "CategoryStreams",
            "variables": { "gameId": game_id, "first": limit },
            "query": query,
        })
    } else {
        let query = "query CategoryStreamsByName($name: String!, $first: Int!) { \
            game(name: $name) { \
                streams(first: $first) { edges { node { broadcaster { login displayName profileImageURL(width: 150) } title viewersCount game { id name } previewImageURL(width: 480, height: 270) } } } \
            } \
        }";
        serde_json::json!({
            "operationName": "CategoryStreamsByName",
            "variables": { "name": game_name, "first": limit },
            "query": query,
        })
    };

    let body = post_gql(client, &payload, "category").await?;
    parse_gql_category_channels(&body)
}

async fn post_gql(
    client: &reqwest::Client,
    payload: &serde_json::Value,
    what: &str,
) -> Result<String, String> {
    let response = client
        .post(TWITCH_GQL_URL)
        .timeout(Duration::from_secs(10))
        .header("Client-ID", TWITCH_PUBLIC_CLIENT_ID)
        .json(payload)
        .send()
        .await
        .map_err(|e| format!("Failed to reach Twitch {what}: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Twitch {what} lookup returned HTTP {}",
            response.status()
        ));
    }

    response
        .text()
        .await
        .map_err(|e| format!("Failed reading Twitch {what} response: {e}"))
}

/// Resolves a channel login to its numeric Twitch user id via the public web GQL API.
/// Chat emote providers (BTTV / FFZ / 7TV) are keyed by this id.
pub async fn fetch_user_id(client: &reqwest::Client, channel: &str) -> Result<String, String> {
    let query = format!("{{ user(login: \"{channel}\") {{ id }} }}");

    let response = client
        .post(TWITCH_GQL_URL)
        .timeout(Duration::from_secs(6))
        .header("Client-ID", TWITCH_PUBLIC_CLIENT_ID)
        .json(&serde_json::json!({ "query": query }))
        .send()
        .await
        .map_err(|e| format!("Failed to resolve channel id: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Twitch user lookup returned HTTP {}",
            response.status()
        ));
    }

    let body = response
        .text()
        .await
        .map_err(|e| format!("Failed reading Twitch user response: {e}"))?;

    parse_gql_user_id(&body)
}

/// Fetches channel title, category, avatar, and live viewer count in one call.
pub async fn fetch_channel_info(
    client: &reqwest::Client,
    channel: &str,
) -> Result<ChannelInfo, String> {
    let query = "query ChannelInfo($login: String!) { \
        user(login: $login) { login displayName profileImageURL(width: 150) \
        stream { title viewersCount game { id name } } } }";

    let response = client
        .post(TWITCH_GQL_URL)
        .timeout(Duration::from_secs(8))
        .header("Client-ID", TWITCH_PUBLIC_CLIENT_ID)
        .json(&serde_json::json!({
            "query": query,
            "variables": { "login": channel },
        }))
        .send()
        .await
        .map_err(|e| format!("Failed to reach Twitch channel lookup: {e}"))?;

    if !response.status().is_success() {
        return Err(format!(
            "Twitch channel lookup returned HTTP {}",
            response.status()
        ));
    }

    let body = response
        .text()
        .await
        .map_err(|e| format!("Failed reading Twitch channel response: {e}"))?;

    parse_gql_channel_info(&body)
}

fn parse_gql_channel_info(json_body: &str) -> Result<ChannelInfo, String> {
    let parsed: GqlInfoResponse = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Twitch channel JSON: {e}"))?;

    if let Some(errors) = parsed.errors
        && let Some(first) = errors.first()
    {
        return Err(format!("Twitch GraphQL error: {}", first.message));
    }

    let user = parsed
        .data
        .and_then(|data| data.user)
        .ok_or_else(|| "Twitch channel was not found.".to_string())?;
    let stream = user.stream;
    Ok(ChannelInfo {
        login: user.login.trim().to_ascii_lowercase(),
        display_name: user
            .display_name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| user.login.clone()),
        title: stream
            .as_ref()
            .and_then(|stream| stream.title.clone())
            .unwrap_or_default()
            .trim()
            .to_string(),
        game: stream
            .as_ref()
            .and_then(|stream| stream.game.as_ref())
            .and_then(|game| game.name.clone())
            .unwrap_or_default(),
        game_id: stream
            .as_ref()
            .and_then(|stream| stream.game.as_ref())
            .and_then(|game| game.id.clone())
            .unwrap_or_default(),
        avatar_url: user.profile_image_url.unwrap_or_default(),
        viewers_count: stream
            .as_ref()
            .and_then(|stream| stream.viewers_count)
            .unwrap_or(0),
        live: stream.is_some(),
    })
}

fn parse_gql_user_id(json_body: &str) -> Result<String, String> {
    let parsed: GqlUserResponse = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Twitch user JSON: {e}"))?;

    if let Some(errors) = parsed.errors
        && let Some(first) = errors.first()
    {
        return Err(format!("Twitch GraphQL error: {}", first.message));
    }

    parsed
        .data
        .and_then(|d| d.user)
        .map(|u| u.id)
        .filter(|id| !id.trim().is_empty())
        .ok_or_else(|| "Twitch user was not found.".to_string())
}

fn channels_from_edges(edges: Vec<GqlEdge>) -> Vec<TopChannel> {
    let mut channels: Vec<TopChannel> = edges
        .into_iter()
        .filter_map(|edge| edge.node)
        .filter_map(|node| {
            let broadcaster = node.broadcaster?;
            let login = broadcaster.login.trim().to_ascii_lowercase();
            if login.is_empty() {
                return None;
            }
            let display_name = broadcaster
                .display_name
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| login.clone());
            let (game_id, game) = match node.game {
                Some(game) => (
                    game.id.unwrap_or_default().trim().to_string(),
                    game.name
                        .filter(|s| !s.trim().is_empty())
                        .map(|s| s.trim().to_string())
                        .unwrap_or_default(),
                ),
                None => (String::new(), "Just Chatting".to_string()),
            };
            Some(TopChannel {
                login,
                display_name,
                title: node
                    .title
                    .unwrap_or_default()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" "),
                game,
                game_id,
                viewers_count: node.viewers_count.unwrap_or(0),
                preview_url: node.preview_image_url.unwrap_or_default(),
                avatar_url: broadcaster.profile_image_url.unwrap_or_default(),
            })
        })
        .collect();

    channels.sort_by_key(|channel| std::cmp::Reverse(channel.viewers_count));
    channels
}

pub fn parse_gql_top_channels(json_body: &str) -> Result<Vec<TopChannel>, String> {
    let parsed: GqlResponse = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Twitch directory JSON: {e}"))?;

    // Twitch can return field-level errors for optional decorations (for
    // example an unsupported avatar width) alongside usable stream data. Only
    // treat GraphQL errors as fatal when the response yields no data at all.
    let graphql_error = parsed
        .errors
        .as_ref()
        .and_then(|errors| errors.first())
        .map(|error| format!("Twitch GraphQL error: {}", error.message));
    let data = parsed.data.unwrap_or_default();
    let channels = data
        .streams
        .map(|streams| channels_from_edges(streams.edges))
        .unwrap_or_default();
    if channels.is_empty()
        && let Some(error) = graphql_error
    {
        return Err(error);
    }
    Ok(channels)
}

pub fn parse_gql_directory(json_body: &str) -> Result<DirectoryData, String> {
    let parsed: GqlDirectoryResponse = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Twitch directory JSON: {e}"))?;

    let graphql_error = parsed
        .errors
        .as_ref()
        .and_then(|errors| errors.first())
        .map(|error| format!("Twitch GraphQL error: {}", error.message));
    let Some(data) = parsed.data else {
        return match graphql_error {
            Some(error) => Err(error),
            None => Ok(DirectoryData::default()),
        };
    };
    let channels = data
        .streams
        .map(|streams| channels_from_edges(streams.edges))
        .unwrap_or_default();
    let mut categories: Vec<Category> = data
        .games
        .map(|games| {
            games
                .edges
                .into_iter()
                .filter_map(|edge| edge.node)
                .filter_map(|node| {
                    let name = node
                        .name
                        .filter(|value| !value.trim().is_empty())
                        .or_else(|| {
                            node.slug
                                .clone()
                                .filter(|value| !value.trim().is_empty())
                        })?;
                    let slug = node
                        .slug
                        .filter(|value| !value.trim().is_empty())
                        .unwrap_or_else(|| name.to_ascii_lowercase().replace(' ', "-"));
                    Some(Category {
                        id: node.id.unwrap_or_default(),
                        name: name.trim().to_string(),
                        slug,
                        box_art_url: node.box_art_url.unwrap_or_default(),
                        viewers_count: node.viewers_count.unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    categories.sort_by_key(|category| std::cmp::Reverse(category.viewers_count));
    if channels.is_empty()
        && categories.is_empty()
        && let Some(error) = graphql_error
    {
        return Err(error);
    }
    Ok(DirectoryData {
        channels,
        categories,
    })
}

pub fn parse_gql_category_channels(json_body: &str) -> Result<Vec<TopChannel>, String> {
    let parsed: GqlCategoryResponse = serde_json::from_str(json_body)
        .map_err(|e| format!("Failed parsing Twitch category JSON: {e}"))?;

    let graphql_error = parsed
        .errors
        .as_ref()
        .and_then(|errors| errors.first())
        .map(|error| format!("Twitch GraphQL error: {}", error.message));
    let channels = parsed
        .data
        .and_then(|d| d.game)
        .and_then(|g| g.streams)
        .map(|s| channels_from_edges(s.edges))
        .unwrap_or_default();
    if channels.is_empty()
        && let Some(error) = graphql_error
    {
        return Err(error);
    }
    Ok(channels)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_channel_handles_urls_and_handles() {
        assert_eq!(sanitize_channel("xQc").unwrap(), "xqc");
        assert_eq!(sanitize_channel(" @Squeezie ").unwrap(), "squeezie");
        assert_eq!(
            sanitize_channel("https://www.twitch.tv/jynxzi?referrer=raid").unwrap(),
            "jynxzi"
        );
        assert_eq!(sanitize_channel("twitch.tv/caedrel/").unwrap(), "caedrel");
        assert!(sanitize_channel("").is_err());
        assert!(sanitize_channel("bad channel!").is_err());
    }

    #[test]
    fn parses_and_sorts_gql_top_channels() {
        let sample = r#"{
            "data": {
                "streams": {
                    "edges": [
                        {
                            "node": {
                                "broadcaster": {
                                    "login": "alpha",
                                    "displayName": "Alpha",
                                    "profileImageURL": "https://example.com/a.png"
                                },
                                "title": "First",
                                "viewersCount": 1200,
                                "game": { "name": "Chess" },
                                "previewImageURL": "https://example.com/p1.jpg"
                            }
                        },
                        {
                            "node": {
                                "broadcaster": {
                                    "login": "beta",
                                    "displayName": "Beta",
                                    "profileImageURL": "https://example.com/b.png"
                                },
                                "title": "Second",
                                "viewersCount": 5400,
                                "game": null,
                                "previewImageURL": "https://example.com/p2.jpg"
                            }
                        }
                    ]
                }
            }
        }"#;

        let parsed = parse_gql_top_channels(sample).unwrap();
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].login, "beta");
        assert_eq!(parsed[0].viewers_count, 5400);
        assert_eq!(parsed[0].game, "Just Chatting");
        assert_eq!(parsed[1].login, "alpha");
    }

    #[test]
    fn parses_directory_with_categories() {
        let sample = r#"{
            "data": {
                "streams": {
                    "edges": [
                        {
                            "node": {
                                "broadcaster": { "login": "alpha", "displayName": "Alpha", "profileImageURL": "https://example.com/a.png" },
                                "title": "First",
                                "viewersCount": 1200,
                                "game": { "name": "Chess" },
                                "previewImageURL": "https://example.com/p1.jpg"
                            }
                        }
                    ]
                },
                "games": {
                    "edges": [
                        {
                            "node": {
                                "id": "509658",
                                "name": "Just Chatting",
                                "slug": "just-chatting",
                                "viewersCount": 320000,
                                "boxArtURL": "https://static-cdn.jtvnw.net/ttv-boxart/509658-285x380.jpg"
                            }
                        },
                        {
                            "node": {
                                "id": "21779",
                                "name": "League of Legends",
                                "slug": "league-of-legends",
                                "viewersCount": 180000,
                                "boxArtURL": "https://static-cdn.jtvnw.net/ttv-boxart/21779-285x380.jpg"
                            }
                        }
                    ]
                }
            }
        }"#;

        let directory = parse_gql_directory(sample).unwrap();
        assert_eq!(directory.channels.len(), 1);
        assert_eq!(directory.channels[0].login, "alpha");
        assert_eq!(directory.categories.len(), 2);
        assert_eq!(directory.categories[0].name, "Just Chatting");
        assert_eq!(directory.categories[0].slug, "just-chatting");
        assert_eq!(directory.categories[0].viewers_count, 320_000);
        assert!(directory.categories[0].box_art_url.ends_with("509658-285x380.jpg"));
        assert_eq!(directory.categories[1].name, "League of Legends");
        assert!(parse_gql_directory(r#"{"errors":[{"message":"boom"}]}"#).is_err());
    }

    #[test]
    fn parses_category_streams() {
        let sample = r#"{
            "data": {
                "game": {
                    "streams": {
                        "edges": [
                            {
                                "node": {
                                    "broadcaster": { "login": "beta", "displayName": "Beta", "profileImageURL": "https://example.com/b.png" },
                                    "title": "Second",
                                    "viewersCount": 5400,
                                    "game": { "name": "Chess" },
                                    "previewImageURL": "https://example.com/p2.jpg"
                                }
                            }
                        ]
                    }
                }
            }
        }"#;
        let channels = parse_gql_category_channels(sample).unwrap();
        assert_eq!(channels.len(), 1);
        assert_eq!(channels[0].login, "beta");
        assert_eq!(channels[0].viewers_count, 5400);

        let empty = r#"{"data":{"game":null}}"#;
        assert!(parse_gql_category_channels(empty).unwrap().is_empty());
    }

    #[test]
    fn parses_gql_channel_info() {
        let live = r#"{
            "data": {
                "user": {
                    "login": "Xqc",
                    "displayName": "xQc",
                    "profileImageURL": "https://example.com/avatar.png",
                    "stream": {
                        "title": "HUGE subathon",
                        "viewersCount": 38941,
                        "game": { "name": "Just Chatting" }
                    }
                }
            }
        }"#;
        let info = parse_gql_channel_info(live).unwrap();
        assert_eq!(info.login, "xqc");
        assert_eq!(info.display_name, "xQc");
        assert_eq!(info.title, "HUGE subathon");
        assert_eq!(info.game, "Just Chatting");
        assert_eq!(info.viewers_count, 38941);
        assert!(info.live);

        let offline = r#"{"data":{"user":{"login":"quiet","displayName":null,"profileImageURL":null,"stream":null}}}"#;
        let info = parse_gql_channel_info(offline).unwrap();
        assert_eq!(info.display_name, "quiet");
        assert!(!info.live);
        assert_eq!(info.viewers_count, 0);

        assert!(parse_gql_channel_info(r#"{"data":{"user":null}}"#).is_err());
    }
}
