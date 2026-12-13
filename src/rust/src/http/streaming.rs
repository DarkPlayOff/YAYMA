use super::*;
use crate::api::models::AudioQuality;
use std::collections::HashMap;
use yandex_music::api::track::{
    get_file_info::GetFileInfoOptions, get_file_info_batch::GetFileInfoBatchOptions,
    get_tracks::GetTracksOptions,
};
use yandex_music::client::retry::with_retry;
use yandex_music::model::{
    info::file_info::{Codec, Quality, TrackFileInfo},
    track::Track,
};

impl ApiService {
    pub async fn fetch_tracks(&self, track_ids: Vec<String>) -> Result<Vec<Track>> {
        let opts = GetTracksOptions::new(track_ids);
        Ok(self.client.get_tracks(&opts).await?)
    }

    pub async fn fetch_file_info_batch(
        &self,
        track_ids: Vec<String>,
        quality: Quality,
    ) -> Result<Vec<TrackFileInfo>> {
        let opts = GetFileInfoBatchOptions::new(track_ids).quality(quality);
        Ok(with_retry(|| self.file_info_client.get_file_info_batch(&opts)).await?)
    }

    fn map_quality(quality: AudioQuality) -> Quality {
        match quality {
            AudioQuality::High => Quality::Lossless,
            AudioQuality::Normal => Quality::Normal,
            AudioQuality::Low => Quality::Low,
        }
    }

    fn codec_by_name(name: &str) -> Option<Codec> {
        Codec::all().into_iter().find(|c| c.to_string() == name)
    }

    async fn fetch_track_url_with_codec(
        &self,
        track_id: String,
        quality: AudioQuality,
        preferred_codec: Option<&str>,
    ) -> Result<(String, String)> {
        let mut opts = GetFileInfoOptions::new(track_id).quality(Self::map_quality(quality));
        if let Some(codec) = preferred_codec.and_then(Self::codec_by_name) {
            opts = opts.codecs([codec]);
        }

        let info = with_retry(|| self.file_info_client.get_file_info(&opts)).await?;
        Ok((info.url, info.codec))
    }

    pub async fn fetch_track_stream_info(&self, track_id: String) -> Result<TrackStreamInfo> {
        // FckCensor: a replacement stream (remote storage or manual URL)
        // plays instead of the censored catalog audio.
        if let Some(url) = crate::spoof::audio_url(&track_id) {
            return Ok(TrackStreamInfo {
                codec: crate::spoof::codec_for_url(&url),
                url,
                mirror_urls: Vec::new(),
                bitrate_kbps: 0,
            });
        }
        let opts = GetFileInfoOptions::new(track_id).quality(Self::map_quality(self.get_quality()));
        let info = with_retry(|| self.file_info_client.get_file_info(&opts)).await?;
        let mirror_urls = info
            .urls
            .iter()
            .filter(|u| *u != &info.url)
            .cloned()
            .collect();
        Ok(TrackStreamInfo {
            url: info.url,
            mirror_urls,
            codec: info.codec,
            bitrate_kbps: info.bitrate,
        })
    }

    pub async fn fetch_track_url(&self, track_id: String) -> Result<(String, String)> {
        self.fetch_track_url_with_codec(track_id, self.get_quality(), None)
            .await
    }

    pub async fn fetch_track_url_for_download(&self, track_id: String) -> Result<(String, String)> {
        if let Some(url) = crate::spoof::audio_url(&track_id) {
            let codec = crate::spoof::codec_for_url(&url);
            return Ok((url, codec));
        }
        // Try the same fetch as playback first (favors FLAC for Lossless quality)
        let (url, codec) = self.fetch_track_url(track_id.clone()).await?;

        // If it's already FLAC or MP3, we are happy.
        if codec.contains("flac") || codec.contains("mp3") {
            return Ok((url, codec));
        }

        // If it's AAC, we try to force MP3 instead because raw AAC doesn't support tags well.
        let quality = self.get_quality();
        if let Ok(res) = self
            .fetch_track_url_with_codec(track_id, quality, Some("mp3"))
            .await
        {
            return Ok(res);
        }

        Ok((url, codec))
    }

    pub async fn fetch_track_urls_batch(
        &self,
        track_ids: Vec<String>,
    ) -> Result<Vec<(String, TrackStreamInfo)>> {
        // FckCensor replacement streams resolve locally; only the remaining
        // ids go to the catalog batch endpoint, in original order.
        let mut replaced: HashMap<String, TrackStreamInfo> = HashMap::new();
        let mut catalog_ids: Vec<String> = Vec::new();
        for id in &track_ids {
            if let Some(url) = crate::spoof::audio_url(id) {
                replaced.insert(
                    id.clone(),
                    TrackStreamInfo {
                        codec: crate::spoof::codec_for_url(&url),
                        url,
                        mirror_urls: Vec::new(),
                        bitrate_kbps: 0,
                    },
                );
            } else {
                catalog_ids.push(id.clone());
            }
        }

        let mut by_id = replaced;
        if !catalog_ids.is_empty() {
            let quality = self.get_quality();
            let infos = self
                .fetch_file_info_batch(catalog_ids.clone(), Self::map_quality(quality))
                .await?;

            if infos.len() != catalog_ids.len() {
                return Err(Box::from(format!(
                    "get-file-info/batch returned {} results for {} requested tracks",
                    infos.len(),
                    catalog_ids.len()
                )));
            }

            for (track_id, info) in catalog_ids.into_iter().zip(infos) {
                let mirror_urls = info
                    .urls
                    .iter()
                    .filter(|url| *url != &info.url)
                    .cloned()
                    .collect();
                by_id.insert(
                    track_id,
                    TrackStreamInfo {
                        url: info.url,
                        mirror_urls,
                        codec: info.codec,
                        bitrate_kbps: info.bitrate,
                    },
                );
            }
        }

        // Clone, not remove: the caller may pass the same id twice (a
        // duplicated queue entry), and removing would leave the second
        // copy unresolved.
        let mut out = Vec::with_capacity(track_ids.len());
        for track_id in track_ids {
            let info = by_id.get(&track_id).ok_or_else(|| {
                Box::<dyn std::error::Error + Send + Sync>::from(format!(
                    "no stream info resolved for track {track_id}"
                ))
            })?;
            out.push((track_id, info.clone()));
        }
        Ok(out)
    }
}
