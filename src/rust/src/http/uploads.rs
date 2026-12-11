use super::*;
use yandex_music::api::loader::upload::{GetUploadUrlOptions, UgcUpload};

impl ApiService {
    pub async fn fetch_ugc_upload_info(&self, kind: u32, name: &str) -> Result<String> {
        let options =
            GetUploadUrlOptions::new(self.user_id, format!("{}:{kind}", self.user_id), name);
        Ok(self.client.get_upload_url(&options).await?)
    }

    pub async fn upload_ugc_track(&self, url: &str, path: &str) -> Result<String> {
        let name = std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("t.mp3")
            .to_string();
        let bytes = tokio::fs::read(path).await?;
        let upload: UgcUpload = self.client.upload_ugc_track(url, &name, bytes).await?;
        Ok(upload.track_id().unwrap_or_else(|| format!("{upload:?}")))
    }
}
