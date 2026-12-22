//! Single-document native viewer and authenticated WAM file retrieval.
//! Credentials are used only for the map-storage document endpoint and never
//! follow redirects, enter a browser URL, or reach a local file.
use crate::{live,network};
use eframe::egui;
use std::{io::{Cursor,Read,Write},path::PathBuf,sync::{Arc,atomic::{AtomicBool,Ordering},mpsc},time::{Duration,Instant}};
use url::Url;
const LIMIT:u64=16*1024*1024;
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Kind{Png,Jpeg,Webp,Gif,Bmp,Pdf,Svg}
impl Kind{
    fn from_path(path:&str)->Option<Self>{
        match path.rsplit_once('.')?.1.to_ascii_lowercase().as_str(){
            "png"=>Some(Self::Png),"jpg"|"jpeg"=>Some(Self::Jpeg),"webp"=>Some(Self::Webp),"gif"=>Some(Self::Gif),"bmp"=>Some(Self::Bmp),"pdf"=>Some(Self::Pdf),"svg"=>Some(Self::Svg),_=>None,
        }
    }
    fn image(self)->Option<image::ImageFormat>{
        match self{Self::Png=>Some(image::ImageFormat::Png),Self::Jpeg=>Some(image::ImageFormat::Jpeg),Self::Webp=>Some(image::ImageFormat::WebP),Self::Gif=>Some(image::ImageFormat::Gif),Self::Bmp=>Some(image::ImageFormat::Bmp),_=>None}
    }
    fn suffix(self)->&'static str{match self{Self::Png=>"png",Self::Jpeg=>"jpg",Self::Webp=>"webp",Self::Gif=>"gif",Self::Bmp=>"bmp",Self::Pdf=>"pdf",Self::Svg=>"svg"}}
}
#[derive(Clone)]
struct Spec{url:Url,name:String,kind:Kind,private:bool}
fn safe_name(name:&str,kind:Kind)->String{
    let cleaned:String=name.chars().filter(|c|!c.is_control()&&!matches!(c,'/'|'\\'|':'|'*'|'?'|'"'|'<'|'>'|'|')).take(100).collect();
    let stem=cleaned.trim_matches(|c:char|c=='.'||c.is_whitespace());
    if !stem.is_empty()&&Kind::from_path(stem)==Some(kind){stem.to_owned()}
    else{format!("document.{}",kind.suffix())}
}
fn spec(base:&str,root:Option<&Url>,link:&str,name:&str)->Result<Spec,String>{
    if link.is_empty()||link.len()>4096{return Err("Adresse de fichier invalide.".into());}
    let base=network::validated_url(base)?;
    let url=network::validated_url(root.unwrap_or(&base).join(link).map_err(|_|"Adresse de fichier invalide.")?.as_str())?;
    if base.scheme()=="https"&&url.scheme()!="https"{return Err("Fichier sans HTTPS refusé.".into());}
    let lower=url.path().to_ascii_lowercase();
    if lower.contains("%2f")||lower.contains("%5c")||lower.contains("%00")||lower.contains("%25"){return Err("Chemin de fichier invalide.".into());}
    let storage=root.and_then(|r|r.join("private/files/").ok());
    let private=storage.as_ref().is_some_and(|p|url.origin()==p.origin()&&url.path().strip_prefix(p.path()).is_some_and(|s|!s.is_empty()&&!s.contains('/')));
    if lower.contains("/private/files/")&&!private{return Err("Fichier privé hors du stockage de cette salle.".into());}
    if private&&(url.query().is_some()||url.fragment().is_some()){return Err("Adresse privée avec paramètres non autorisée.".into());}
    let kind=Kind::from_path(url.path()).ok_or("Format de fichier non pris en charge.")?;
    let name=safe_name(if name.is_empty(){url.path().rsplit('/').next().unwrap_or("")}else{name},kind);
    Ok(Spec{url,name,kind,private})
}
pub(crate) struct Preview{pub size:[usize;2],pub rgba:Vec<u8>}
struct Data{bytes:Vec<u8>,preview:Option<Preview>}
fn preview(bytes:&[u8],kind:Kind)->Result<Option<Preview>,String>{
    let Some(format)=kind.image()else{
        let valid=match kind{
            Kind::Pdf=>bytes.starts_with(b"%PDF-"),
            Kind::Svg=>std::str::from_utf8(bytes).ok().is_some_and(|s|s.chars().take(4096).collect::<String>().contains("<svg")),
            _=>false,
        };
        return if valid{Ok(None)}else{Err("Le contenu ne correspond pas au format du fichier.".into())};
    };
    if image::guess_format(bytes).ok()!=Some(format){return Err("Le contenu ne correspond pas au format de l’image.".into());}
    let reader=image::ImageReader::with_format(Cursor::new(bytes),format);
    let (w,h)=reader.into_dimensions().map_err(|_|"Dimensions d'image invalides.")?;
    // Large pictures can still be saved; rendering is limited to 4 MP.
    if w==0||h==0||w>4096||h>4096||u64::from(w)*u64::from(h)>4_194_304{return Ok(None);}
    let mut reader=image::ImageReader::with_format(Cursor::new(bytes),format);
    let mut limits=image::Limits::default();limits.max_image_width=Some(4096);limits.max_image_height=Some(4096);limits.max_alloc=Some(32*1024*1024);
    reader.limits(limits);
    let pixels=reader.decode().map_err(|_|"Image non décodable.")?.into_rgba8();
    Ok(Some(Preview{size:[w as usize,h as usize],rgba:pixels.into_raw()}))
}
pub(crate) fn preview_image(bytes:&[u8])->Result<Option<Preview>,String>{
    let kind=match image::guess_format(bytes).ok(){
        Some(image::ImageFormat::Png)=>Kind::Png,Some(image::ImageFormat::Jpeg)=>Kind::Jpeg,
        Some(image::ImageFormat::WebP)=>Kind::Webp,Some(image::ImageFormat::Gif)=>Kind::Gif,
        Some(image::ImageFormat::Bmp)=>Kind::Bmp,_=>return Ok(None),
    };
    preview(bytes,kind)
}
fn fetch(spec:Spec,token:Option<String>,cancel:&AtomicBool)->Result<Data,String>{
    let mut url=spec.url;
    if spec.private{
        let token=token.filter(|s|!s.is_empty()&&s.len()<=16384).ok_or("Autorisation de fichier absente.")?;
        url.query_pairs_mut().append_pair("token",&token);
    }else if token.is_some(){return Err("Jeton hors stockage refusé.".into());}
    let client=network::http_client()?;
    // The client has a no-redirect policy, including for same-origin redirects.
    let response=client.get(url).send().map_err(|_|"Téléchargement impossible.")?;
    if !response.status().is_success(){return Err(format!("Accès au fichier : HTTP {}.",response.status().as_u16()));}
    if response.content_length().is_some_and(|n|n>LIMIT){return Err("Fichier supérieur à 16 Mio.".into());}
    let mut input=response.take(LIMIT+1);let mut bytes=Vec::new();let mut buf=[0u8;32*1024];
    loop{
        if cancel.load(Ordering::Relaxed){return Err("Téléchargement annulé.".into());}
        let n=input.read(&mut buf).map_err(|_|"Lecture du fichier interrompue.")?;
        if n==0{break;}
        bytes.extend_from_slice(&buf[..n]);if bytes.len() as u64>LIMIT{return Err("Fichier supérieur à 16 Mio.".into());}
    }
    if cancel.load(Ordering::Relaxed){return Err("Téléchargement annulé.".into());}
    let preview=preview(&bytes,spec.kind)?;
    Ok(Data{bytes,preview})
}
struct Task{rx:mpsc::Receiver<Result<Data,String>>,cancel:Arc<AtomicBool>}
impl Drop for Task{fn drop(&mut self){self.cancel.store(true,Ordering::Relaxed);}}
#[derive(Default)]
pub struct Files{
    active:Option<Spec>, pending:Option<(u64,Instant)>, task:Option<Task>,
    data:Option<Vec<u8>>, texture:Option<egui::TextureHandle>, path:String,path_picker:crate::dialog::Picker,
    status:String, counter:u64,
}
impl Files{
    pub fn clear(&mut self){
        if let Some(task)=&self.task{task.cancel.store(true,Ordering::Relaxed);}
        self.active=None;self.pending=None;self.data=None;self.texture=None;self.path.clear();self.path_picker.reset();self.status.clear();
    }
    pub fn open(&mut self,ctx:&egui::Context,base:&str,root:Option<&Url>,link:&str,name:&str,session:&live::Session)->Result<(),String>{
        if self.task.is_some()||self.pending.is_some(){return Err("Un document est déjà en cours de chargement.".into());}
        let spec=spec(base,root,link,name)?;
        self.clear();
        let private=spec.private;
        let home=std::env::var_os("USERPROFILE").or_else(||std::env::var_os("HOME")).map(PathBuf::from);
        self.path=home.map(|h|h.join("Downloads").join(&spec.name)).unwrap_or_else(||PathBuf::from(&spec.name)).to_string_lossy().into_owned();
        self.active=Some(spec);
        self.counter=self.counter.wrapping_add(1);let id=self.counter;
        if private{
            self.status="Demande d’autorisation au serveur…".into();
            match session.command(live::Command::FileToken(id)){
                Ok(())=>self.pending=Some((id,Instant::now())),
                Err(e)=>{self.status=e;}
            }
        }else{self.start(ctx,None);}
        ctx.request_repaint();Ok(())
    }
    fn start(&mut self,ctx:&egui::Context,token:Option<String>){
        let Some(spec)=self.active.clone()else{return;};
        let (tx,rx)=mpsc::sync_channel(1);let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();let ui=ctx.clone();
        self.status="Téléchargement du document…".into();self.task=Some(Task{rx,cancel});
        std::thread::spawn(move||{let result=fetch(spec,token,&c);let _=tx.send(result);ui.request_repaint();});
    }
    pub fn token(&mut self,ctx:&egui::Context,id:u64,token:Option<String>){
        if !self.pending.as_ref().is_some_and(|(r,_)|*r==id){return;}
        self.pending=None;
        if token.is_some(){self.start(ctx,token);}else{self.status="Accès au fichier refusé par le serveur.".into();}
    }
    pub fn poll(&mut self,ctx:&egui::Context){
        if self.pending.as_ref().is_some_and(|(_,at)|at.elapsed()>Duration::from_secs(16)){
            self.pending=None;self.status="Autorisation de fichier expirée.".into();
        }
        let result=self.task.as_ref().map(|t|t.rx.try_recv());
        match result{
            Some(Ok(result))=>{
                self.task=None;
                if self.active.is_some(){
                    match result{
                        Ok(data)=>{
                            self.status=format!("Document chargé · {:.1} Mio",data.bytes.len() as f64/1048576.);
                            if let Some(p)=data.preview{self.texture=Some(ctx.load_texture("document-preview",egui::ColorImage::from_rgba_unmultiplied(p.size,&p.rgba),egui::TextureOptions::LINEAR));}
                            self.data=Some(data.bytes);
                        }
                        Err(e)=>self.status=e,
                    }
                }
            }
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.task=None;if self.active.is_some(){self.status="Téléchargement interrompu.".into();}}
            _=>{}
        }
        if self.pending.is_some()||self.task.is_some(){ctx.request_repaint_after(Duration::from_millis(150));}
    }
    fn save(&mut self){
        let Some(data)=self.data.as_ref()else{return;};
        let Some(spec)=self.active.as_ref()else{return;};
        let path=PathBuf::from(self.path.trim());
        // Refuse an extension change and never overwrite an existing file.
        if path.file_name().and_then(|n|n.to_str()).and_then(Kind::from_path)!=Some(spec.kind){self.status="Le nom doit conserver l’extension du document.".into();return;}
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path){
            Ok(mut file)=>{
                if file.write_all(data).is_ok(){self.status="Fichier enregistré.".into();}
                else{self.status="Écriture du fichier interrompue (fichier potentiellement incomplet).".into();}
            }
            Err(_)=>self.status="Impossible d’enregistrer : chemin invalide ou fichier existant.".into(),
        }
    }
    pub fn ui(&mut self,ctx:&egui::Context){
        let Some(spec)=self.active.as_ref()else{return;};
        let mut open=true;let mut save=false;
        egui::Window::new(spec.name.clone()).id(egui::Id::new("native-document")).open(&mut open).default_width(480.).max_width(850.).show(ctx,|ui|{
            ui.label(&self.status);
            if let Some(texture)=&self.texture{
                let size=texture.size_vec2();let factor=(ui.available_width()/size.x).min(450./size.y).min(1.0);
                ui.image((texture.id(),size*factor));
            }else if self.data.is_some(){ui.label("Document disponible à enregistrer. L’aperçu natif est réservé aux images compatibles et de taille raisonnable.");}
            if self.data.is_some(){
                ui.label("Chemin d’enregistrement");
                if let Some(error)=self.path_picker.path_field(ui,&mut self.path,crate::dialog::Mode::Save,"Enregistrer le document",&spec.name){self.status=error;}
                if ui.add_enabled(!self.path_picker.pending(),egui::Button::new("Enregistrer sans écraser")).clicked(){save=true;}
            }
        });
        if save{self.save();}
        if !open{self.clear();}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn token_scope_and_formats(){
        let root=Url::parse("https://storage.example/map-storage/").unwrap();
        let base="https://storage.example/world.json";
        let target=spec(base,Some(&root),"private/files/doc.pdf","test.pdf").unwrap();
        assert!(target.private);assert_eq!(target.name,"test.pdf");
        assert!(spec(base,Some(&root),"https://other.example/private/files/doc.pdf","").is_err());
        assert!(spec(base,Some(&root),"private/files/a%2fb.pdf","").is_err());
        assert!(spec(base,Some(&root),"private/files/doc.pdf?token=bad","").is_err());
        assert!(!spec(base,Some(&root),"https://other.example/picture.png","").unwrap().private);
        assert!(spec(base,Some(&root),"https://other.example/script.exe","").is_err());
        assert!(preview(b"%PDF-1.7",Kind::Pdf).is_ok());
        assert!(preview(b"<html>",Kind::Pdf).is_err());
    }
    #[test]fn authenticated_fetch_and_no_redirect(){
        use std::{io::{BufRead,BufReader,Write},net::TcpListener};
        let listener=TcpListener::bind("127.0.0.1:0").unwrap();
        let root=Url::parse(&format!("http://{}/",listener.local_addr().unwrap())).unwrap();
        let server=std::thread::spawn(move||{
            for i in 0..2{
                let (mut stream,_)=listener.accept().unwrap();let mut line=String::new();
                let mut reader=BufReader::new(&stream);reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("GET /private/files/a.pdf?token=fixture%2Bjwt "));
                loop{let mut header=String::new();if reader.read_line(&mut header).unwrap()==0||header=="\r\n"{break;}}
                drop(reader);
                if i==0{stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 8\r\nConnection: close\r\n\r\n%PDF-1.7").unwrap();}
                else{stream.write_all(b"HTTP/1.1 302 Found\r\nLocation: https://example.invalid/leak\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();}
            }
        });
        let file=spec(root.as_str(),Some(&root),"private/files/a.pdf","a.pdf").unwrap();
        let c=AtomicBool::new(false);
        assert!(fetch(file.clone(),Some("fixture+jwt".into()),&c).is_ok());
        assert!(fetch(file,Some("fixture+jwt".into()),&c).is_err());
        server.join().unwrap();
    }
}
