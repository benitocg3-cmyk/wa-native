//! Matrix attachments are fetched only on explicit request. No thumbnails are
//! preloaded, and ciphertext is authenticated before preview or local saving.
use crate::network;
use matrix_sdk::{attachment::{AttachmentConfig,AttachmentInfo,BaseAudioInfo,BaseFileInfo,BaseImageInfo,BaseVideoInfo},Room};
use matrix_sdk_crypto::{AttachmentDecryptor,MediaEncryptionInfo};
use serde_json::Value;
use std::{io::{Read,Write},path::{Path,PathBuf},sync::Arc,time::Duration};
use url::Url;

const LIMIT:u64=16*1024*1024;
#[derive(Clone)]
pub struct Attachment{
    pub name:String,pub size:Option<u64>,
    server:String,id:String,encrypted:Option<Arc<str>>,
}
pub struct Download{pub name:String,pub bytes:Vec<u8>,pub preview:Option<crate::files::Preview>}
fn safe_name(value:&str)->String{
    let name:String=value.chars().filter(|c|!c.is_control()&&!matches!(c,'/'|'\\'|':'|'*'|'?'|'"'|'<'|'>'|'|')).take(120).collect();
    let name=name.trim_matches(|c:char|c.is_whitespace()||c=='.');
    let stem=name.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved=matches!(stem.as_str(),"CON"|"PRN"|"AUX"|"NUL")||
        (stem.len()==4&&(stem.starts_with("COM")||stem.starts_with("LPT"))&&stem.as_bytes()[3].is_ascii_digit());
    if name.is_empty()||reserved{"piece-jointe".to_owned()}else{name.to_owned()}
}
fn mxc(value:&str)->Option<(String,String)>{
    if value.len()>1024||value.chars().any(|c|c.is_whitespace()||c.is_control()||matches!(c,'%'|'?'|'#'|'\\')){return None;}
    let (server,id)=value.strip_prefix("mxc://")?.split_once('/')?;
    if server.is_empty()||server.contains('@')||id.is_empty()||id.contains('/')||matches!(id,"."|".."){return None;}
    let authority=Url::parse(&format!("https://{server}/")).ok()?;
    if authority.host().is_none()||!authority.username().is_empty()||authority.password().is_some()||authority.path()!="/"{return None;}
    Some((server.to_owned(),id.to_owned()))
}
impl Attachment{
    pub fn from_content(content:&Value)->Option<Self>{
        if !matches!(content.get("msgtype")?.as_str()?,"m.image"|"m.file"|"m.audio"|"m.video"){return None;}
        let (source,encrypted)=if let Some(file)=content.get("file"){
            let raw=serde_json::to_string(file).ok()?;
            if raw.len()>4096{return None;}
            // Require SDK-recognized encrypted-file information, not a plaintext fallback.
            let _:MediaEncryptionInfo=serde_json::from_str(&raw).ok()?;
            (file.get("url")?.as_str()?,Some(Arc::<str>::from(raw)))
        }else{(content.get("url")?.as_str()?,None)};
        let (server,id)=mxc(source)?;
        let name=safe_name(content.get("filename").or_else(||content.get("body")).and_then(Value::as_str).unwrap_or("piece-jointe"));
        let size=content.get("info").and_then(|v|v.get("size")).and_then(Value::as_u64);
        Some(Self{name,size,server,id,encrypted})
    }
    pub(crate) fn retained_bytes(&self)->usize{self.name.capacity()+self.server.capacity()+self.id.capacity()+self.encrypted.as_ref().map_or(0,|s|s.len())+128}
    pub fn label(&self)->String{
        let size=self.size.map(|n|format!(" · {:.1} Mio",n as f64/1048576.)).unwrap_or_default();
        format!("{}{}",self.name,size)
    }
    pub fn allowed(&self)->bool{self.size.is_none_or(|n|n<=LIMIT)}
}
fn download_url(base:&Url,attachment:&Attachment,modern:bool)->Result<Url,String>{
    let mut url=network::validated_url(base.as_str())?;
    if url.query().is_some()||url.fragment().is_some(){return Err("Adresse Matrix invalide.".into());}
    let mut segments=url.path_segments_mut().map_err(|_|"Adresse Matrix invalide.")?;
    segments.pop_if_empty();
    if modern{segments.extend(["_matrix","client","v1","media","download"]);}
    else{segments.extend(["_matrix","media","v3","download"]);}
    segments.push(&attachment.server).push(&attachment.id);
    drop(segments);Ok(url)
}
fn read_limited(input:impl Read)->Result<Vec<u8>,String>{
    let mut data=Vec::new();
    input.take(LIMIT+1).read_to_end(&mut data).map_err(|_|"Lecture ou vérification du fichier interrompue.")?;
    if data.len() as u64>LIMIT{return Err("Fichier supérieur à 16 Mio.".into());}
    Ok(data)
}
fn decode<R:Read>(mut input:R,info:Option<&str>)->Result<Vec<u8>,String>{
    if let Some(info)=info{
        let info:MediaEncryptionInfo=serde_json::from_str(info).map_err(|_|"Clé de fichier invalide.")?;
        let reader=AttachmentDecryptor::new(&mut input,info).map_err(|_|"Chiffrement de fichier incompatible.")?;
        // read_to_end must reach EOF for the SDK's SHA-256 integrity check.
        read_limited(reader)
    }else{read_limited(input)}
}
pub fn download(base:Url,token:String,attachment:Attachment)->Result<Download,String>{
    if !attachment.allowed(){return Err("Fichier supérieur à 16 Mio.".into());}
    let client=reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(8)).timeout(Duration::from_secs(60))
        .redirect(reqwest::redirect::Policy::none()).build().map_err(|_|"Client de téléchargement indisponible.")?;
    let request=|modern|->Result<reqwest::blocking::Response,String>{
        let url=download_url(&base,&attachment,modern)?;
        client.get(url).bearer_auth(&token).send().map_err(|_|"Téléchargement Matrix interrompu.".into())
    };
    let mut response=request(true)?;
    if response.status()==reqwest::StatusCode::NOT_FOUND{
        // Only fall back for an endpoint unsupported by an older homeserver.
        let error=serde_json::from_reader::<_,Value>(response.take(8192)).ok();
        if error.as_ref().and_then(|v|v.get("errcode")).and_then(Value::as_str)==Some("M_UNRECOGNIZED"){response=request(false)?;}
        else{return Err("Fichier Matrix introuvable.".into());}
    }
    if !response.status().is_success(){return Err(format!("Téléchargement Matrix : HTTP {}.",response.status().as_u16()));}
    if response.content_length().is_some_and(|n|n>LIMIT){return Err("Fichier supérieur à 16 Mio.".into());}
    let bytes=decode(response,attachment.encrypted.as_deref())?;
    let preview=crate::files::preview_image(&bytes).ok().flatten();
    Ok(Download{name:attachment.name,bytes,preview})
}
pub fn suggested_path(name:&str)->String{
    let home=std::env::var_os("USERPROFILE").or_else(||std::env::var_os("HOME")).map(PathBuf::from);
    home.map(|h|h.join("Downloads").join(safe_name(name))).unwrap_or_else(||PathBuf::from(safe_name(name))).to_string_lossy().into_owned()
}
pub fn save(path:&str,bytes:&[u8])->Result<(),String>{
    let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(Path::new(path.trim()))
        .map_err(|_|"Chemin invalide ou fichier existant : aucun écrasement.")?;
    file.write_all(bytes).map_err(|_|"Écriture interrompue (fichier potentiellement incomplet).".into())
}
fn read_upload(path:PathBuf)->Result<(String,Vec<u8>),String>{
    let name=path.file_name().and_then(|n|n.to_str()).map(safe_name).ok_or("Nom du fichier invalide.")?;
    let meta=std::fs::metadata(&path).map_err(|_|"Fichier inaccessible.")?;
    if !meta.is_file()||meta.len()>LIMIT{return Err("Choisis un fichier ordinaire de 16 Mio maximum.".into());}
    let file=std::fs::File::open(path).map_err(|_|"Fichier inaccessible.")?;
    if !file.metadata().map_err(|_|"Fichier inaccessible.")?.is_file(){return Err("Fichier ordinaire requis.".into());}
    Ok((name,read_limited(file)?))
}
fn mime(name:&str,data:&[u8])->&'static str{
    if let Ok(format)=image::guess_format(data){return match format{
        image::ImageFormat::Png=>"image/png",image::ImageFormat::Jpeg=>"image/jpeg",image::ImageFormat::Gif=>"image/gif",
        image::ImageFormat::WebP=>"image/webp",image::ImageFormat::Bmp=>"image/bmp",_=>"application/octet-stream",
    };}
    match name.rsplit_once('.').map(|(_,e)|e.to_ascii_lowercase()).as_deref(){
        Some("pdf") if data.starts_with(b"%PDF-")=>"application/pdf",
        Some("txt"|"csv"|"log") if std::str::from_utf8(data).is_ok()=>"text/plain",
        Some("mp3")=>"audio/mpeg",Some("wav")=>"audio/wav",Some("ogg")=>"audio/ogg",
        Some("flac")=>"audio/flac",Some("mp4")=>"video/mp4",Some("webm")=>"video/webm",
        _=>"application/octet-stream",
    }
}
pub async fn upload(room:Room,path:String)->Result<(),String>{
    let (name,data)=tokio::task::spawn_blocking(move||read_upload(PathBuf::from(path))).await.map_err(|_|"Lecture interrompue.")??;
    let mime_name=mime(&name,&data);
    let mime=mime_name.parse().map_err(|_|"Type de fichier invalide.")?;
    let size=Some(matrix_sdk::ruma::UInt::try_from(data.len() as u64).map_err(|_|"Taille invalide.")?);
    let info=if mime_name.starts_with("image/"){AttachmentInfo::Image(BaseImageInfo{size,..Default::default()})}
        else if mime_name.starts_with("audio/"){AttachmentInfo::Audio(BaseAudioInfo{size,..Default::default()})}
        else if mime_name.starts_with("video/"){AttachmentInfo::Video(BaseVideoInfo{size,..Default::default()})}
        else{AttachmentInfo::File(BaseFileInfo{size})};
    // The official SDK selects encrypted upload automatically in encrypted rooms.
    room.send_attachment(name,&mime,data,AttachmentConfig::new().info(info)).await.map_err(|_|"Pièce jointe non envoyée.".to_owned())?;
    Ok(())
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn scoped_mxc_and_names(){
        assert_eq!(safe_name("../NUL"),"piece-jointe");
        assert!(mxc("mxc://host/x/y").is_none());assert!(mxc("mxc://user@host/id").is_none());
        assert!(mxc("https://host/id").is_none());assert!(mxc("mxc://host/..").is_none());
        let a=Attachment::from_content(&serde_json::json!({"msgtype":"m.file","body":"hello.txt","url":"mxc://remote.example/id","info":{"size":9}})).unwrap();
        let base=Url::parse("https://matrix.example/").unwrap();
        assert_eq!(download_url(&base,&a,true).unwrap().as_str(),"https://matrix.example/_matrix/client/v1/media/download/remote.example/id");
        assert!(Attachment::from_content(&serde_json::json!({"msgtype":"m.file","body":"x","url":"mxc://host/id","file":{"url":"mxc://host/id"}})).is_none());
    }
    #[test]fn encrypted_integrity_and_size(){
        use matrix_sdk_crypto::AttachmentEncryptor;
        let mut input=std::io::Cursor::new(b"some private fixture");
        let mut encryptor=AttachmentEncryptor::new(&mut input);
        let mut cipher=Vec::new();encryptor.read_to_end(&mut cipher).unwrap();
        let info=serde_json::to_string(&encryptor.finish()).unwrap();
        assert_eq!(decode(cipher.as_slice(),Some(&info)).unwrap(),b"some private fixture");
        cipher[0]^=1;assert!(decode(cipher.as_slice(),Some(&info)).is_err());
        assert!(read_limited(std::io::repeat(0).take(LIMIT+1)).is_err());
    }
}
