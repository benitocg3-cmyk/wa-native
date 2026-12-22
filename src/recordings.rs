//! Server-owned recording library. Video data is streamed to disk; no video
//! or signed URL is persisted in the application's preferences.
use eframe::egui;
use prost::Message;
use std::{io::Write,path::PathBuf,sync::{Arc,atomic::{AtomicU64,Ordering},mpsc},time::{Duration,Instant}};
use crate::{live,network};
#[derive(Clone,PartialEq,Message)]
pub struct ListQuery{#[prost(string,optional,tag="2")]pub uuid:Option<String>}
#[derive(Clone,PartialEq,Message)]
pub struct ListAnswer{#[prost(message,repeated,tag="1")]pub recordings:Vec<Recording>}
#[derive(Clone,PartialEq,Message)]
pub struct Recording{
    #[prost(string,tag="1")]pub timestamp:String,#[prost(string,tag="2")]pub base_filename:String,
    #[prost(message,optional,tag="3")]pub video_file:Option<VideoFile>,#[prost(string,tag="4")]pub poster_url:String,
}
#[derive(Clone,PartialEq,Message)]
pub struct VideoFile{#[prost(string,tag="1")]pub key:String,#[prost(string,tag="2")]pub filename:String,#[prost(uint64,optional,tag="3")]pub size:Option<u64>}
#[derive(Clone,PartialEq,Message)]
pub struct DeleteQuery{#[prost(string,tag="1")]pub recording_id:String}
#[derive(Clone,PartialEq,Message)]
pub struct DeleteAnswer{#[prost(bool,tag="1")]pub success:bool,#[prost(string,optional,tag="2")]pub error_message:Option<String>}
#[derive(Clone,PartialEq,Message)]
pub struct SignedQuery{#[prost(string,tag="1")]pub key:String}
#[derive(Clone,PartialEq,Message)]
pub struct SignedAnswer{#[prost(string,tag="1")]pub signed_url:String}
#[derive(Clone,PartialEq,Message)]
pub struct ThumbnailsQuery{#[prost(string,tag="1")]pub base_filename:String}
#[derive(Clone,PartialEq,Message)]
pub struct ThumbnailsAnswer{#[prost(string,repeated,tag="1")]pub urls:Vec<String>}
pub enum Request{List,Delete(String),Signed(String),Thumbnails(String)}
pub enum Reply{List(Vec<Recording>),Delete(bool),Signed(String),Thumbnails(Vec<String>)}
fn name(value:&str)->bool{
    !value.is_empty()&&value.len()<=255&&!value.starts_with('.')&&!value.chars().any(|c|c.is_control()||matches!(c,'/'|'\\'|'?'|'#'|':'|'*'|'"'|'<'|'>'|'|'))
}
fn key(value:&str)->bool{!value.is_empty()&&value.len()<=1024&&!value.chars().any(char::is_control)}
fn url(value:&str)->bool{value.len()<=8192&&network::validated_url(value).is_ok_and(|u|u.fragment().is_none())}
impl Request{
    pub fn query(&self)->Option<crate::space::QueryKind>{
        use crate::space::QueryKind;
        match self{
            Self::List=>Some(QueryKind::RecordingList(ListQuery{uuid:None})),
            Self::Delete(id) if name(id)=>Some(QueryKind::RecordingDelete(DeleteQuery{recording_id:id.clone()})),
            Self::Signed(id) if key(id)=>Some(QueryKind::RecordingSigned(SignedQuery{key:id.clone()})),
            Self::Thumbnails(id) if name(id)=>Some(QueryKind::RecordingThumbnails(ThumbnailsQuery{base_filename:id.clone()})),
            _=>None,
        }
    }
    pub fn answer(self,answer:Option<crate::space::AnswerKind>)->Result<Reply,String>{
        use crate::space::AnswerKind;
        match (self,answer){
            (Self::List,Some(AnswerKind::RecordingList(list)))=>{
                let mut records=list.recordings.into_iter().filter(|r|r.video_file.as_ref().is_some_and(|f|name(&f.filename)&&f.filename.to_ascii_lowercase().ends_with(".mp4")&&key(&f.key)))
                    .take(500).map(|mut r|{
                        r.timestamp=r.timestamp.chars().take(80).collect();
                        if !name(&r.base_filename){r.base_filename.clear();}
                        if !url(&r.poster_url){r.poster_url.clear();}
                        r
                    }).collect::<Vec<_>>();
                records.sort_by(|a,b|b.timestamp.cmp(&a.timestamp));Ok(Reply::List(records))
            }
            (Self::Delete(_),Some(AnswerKind::RecordingDelete(answer)))=>Ok(Reply::Delete(answer.success)),
            (Self::Signed(_),Some(AnswerKind::RecordingSigned(answer))) if url(&answer.signed_url)=>Ok(Reply::Signed(answer.signed_url)),
            (Self::Thumbnails(_),Some(AnswerKind::RecordingThumbnails(answer)))=>Ok(Reply::Thumbnails(answer.urls.into_iter().filter(|s|url(s)).take(40).collect())),
            _=>Err("Commande d’enregistrement refusée ou indisponible.".into()),
        }
    }
}
const MAX_VIDEO:u64=8*1024*1024*1024;
struct Transfer{rx:mpsc::Receiver<Result<PathBuf,String>>,cancel:tokio::sync::watch::Sender<bool>,progress:Arc<AtomicU64>,size:Option<u64>}
impl Drop for Transfer{fn drop(&mut self){self.cancel.send_replace(true);}}
async fn stream_video(url:String,path:PathBuf,size:Option<u64>,progress:Arc<AtomicU64>,mut cancel:tokio::sync::watch::Receiver<bool>)->Result<PathBuf,String>{
    let url=network::validated_url(&url)?;
    if size.is_some_and(|n|n>MAX_VIDEO){return Err("Vidéo supérieure à 8 Gio.".into());}
    let client=reqwest::Client::builder().connect_timeout(Duration::from_secs(8)).redirect(reqwest::redirect::Policy::none())
        .build().map_err(|_|"Client de téléchargement indisponible.")?;
    let mut response=tokio::select!{
        _=cancel.changed()=>return Err("Téléchargement annulé.".into()),
        result=tokio::time::timeout(Duration::from_secs(30),client.get(url).send())=>result.map_err(|_|"Téléchargement expiré.")?.map_err(|_|"Téléchargement impossible.")?,
    };
    if !response.status().is_success(){return Err(format!("Téléchargement : HTTP {}.",response.status().as_u16()));}
    let declared=response.content_length();
    if declared.is_some_and(|n|n>MAX_VIDEO)||size.zip(declared).is_some_and(|(a,b)|a!=b){return Err("Taille du fichier incohérente ou excessive.".into());}
    let mut file=std::fs::OpenOptions::new().create_new(true).write(true).open(&path).map_err(|_|"Chemin invalide ou fichier existant : aucun écrasement.")?;
    let result=async{
        let mut written=0u64;
        loop{
            if *cancel.borrow(){return Err("Téléchargement annulé.".to_owned());}
            let chunk=tokio::select!{
                _=cancel.changed()=>return Err("Téléchargement annulé.".to_owned()),
                result=tokio::time::timeout(Duration::from_secs(30),response.chunk())=>result.map_err(|_|"Lecture expirée.".to_owned())?.map_err(|_|"Lecture interrompue.".to_owned())?,
            };
            let Some(chunk)=chunk else{break;};
            written=written.saturating_add(chunk.len() as u64);
            if written>MAX_VIDEO||size.or(declared).is_some_and(|n|written>n){return Err("Vidéo trop volumineuse ou taille incohérente.".into());}
            file.write_all(&chunk).map_err(|_|"Écriture interrompue.".to_owned())?;
            progress.store(written,Ordering::Relaxed);
        }
        if size.or(declared).is_some_and(|n|n!=written)||written==0{return Err("Vidéo incomplète.".into());}
        file.flush().map_err(|_|"Écriture interrompue.".to_owned())?;Ok(())
    }.await;
    drop(file);
    match result{Ok(())=>Ok(path),Err(error)=>{let _=std::fs::remove_file(&path);Err(error)}}
}
fn start_transfer(ctx:&egui::Context,url:String,path:PathBuf,size:Option<u64>)->Transfer{
    let (tx,rx)=mpsc::sync_channel(1);let (cancel,stop)=tokio::sync::watch::channel(false);
    let progress=Arc::new(AtomicU64::new(0));let counter=progress.clone();let ui=ctx.clone();
    std::thread::spawn(move||{
        let result=tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_|"Téléchargement indisponible.".to_owned())
            .and_then(|rt|rt.block_on(stream_video(url,path,size,counter,stop)));
        let _=tx.send(result);ui.request_repaint();
    });
    Transfer{rx,cancel,progress,size}
}
struct PreviewTask{rx:mpsc::Receiver<Result<Option<crate::files::Preview>,String>>,id:String}
fn preview_task(ctx:&egui::Context,id:String,link:String)->PreviewTask{
    let (tx,rx)=mpsc::sync_channel(1);let ui=ctx.clone();
    std::thread::spawn(move||{
        let result=(||{let url=network::validated_url(&link)?;let client=network::http_client()?;
            let data=network::bytes(client.get(url).send().map_err(|_|"Aperçu indisponible.")?)?;
            crate::files::preview_image(&data)
        })();let _=tx.send(result);ui.request_repaint();
    });
    PreviewTask{rx,id}
}
enum PendingKind{List,Delete(String),Download(PathBuf,Option<u64>),Thumbnails(String)}
struct Pending{request:u64,kind:PendingKind,at:Instant}
#[derive(Default)]
pub struct Library{
    pub visible:bool,loaded:bool,rows:Vec<Recording>,selected:Option<String>,path:String,path_picker:crate::dialog::Picker,status:String,pending:Option<Pending>,counter:u64,
    transfer:Option<Transfer>,saved:Option<PathBuf>,preview:Option<egui::TextureHandle>,preview_task:Option<PreviewTask>,
    thumbnails:Vec<String>,thumbnail_idx:usize,confirm_delete:bool,
}
impl Library{
    pub fn clear(&mut self){*self=Self::default();}
    fn request(&mut self,session:&live::Session,q:Request,kind:PendingKind){
        if self.pending.is_some(){return;}
        self.counter=self.counter.wrapping_add(1);let request=self.counter;
        if session.command(live::Command::Recording{request,query:q}).is_ok(){
            self.pending=Some(Pending{request,kind,at:Instant::now()});self.status="Demande au serveur…".into();
        }else{self.status="Commande indisponible.".into();}
    }
    pub fn result(&mut self,ctx:&egui::Context,request:u64,result:Result<Reply,String>){
        if self.pending.as_ref().is_none_or(|p|p.request!=request){return;}
        let pending=self.pending.take().unwrap();
        match (pending.kind,result){
            (PendingKind::List,Ok(Reply::List(rows)))=>{self.rows=rows;self.loaded=true;self.status.clear();if self.selected.as_ref().is_some_and(|id|!self.rows.iter().any(|r|r.video_file.as_ref().is_some_and(|f|&f.filename==id))){self.select(None);}}
            (PendingKind::Delete(name),Ok(Reply::Delete(true)))=>{self.rows.retain(|r|r.video_file.as_ref().is_none_or(|f|f.filename!=name));self.select(None);self.status="Enregistrement supprimé par le serveur.".into();}
            (PendingKind::Delete(_),Ok(Reply::Delete(false)))=>self.status="Suppression refusée.".into(),
            (PendingKind::Download(path,size),Ok(Reply::Signed(url)))=>{
                self.saved=None;self.transfer=Some(start_transfer(ctx,url,path,size));self.status="Téléchargement en cours…".into();
            }
            (PendingKind::Thumbnails(id),Ok(Reply::Thumbnails(urls))) if self.selected.as_ref()==Some(&id)=>{
                self.thumbnails=urls;self.thumbnail_idx=0;self.status.clear();
                if let Some(link)=self.thumbnails.first(){self.preview_task=Some(preview_task(ctx,id,link.clone()));}
            }
            (_,Err(e))=>self.status=e,
            _=>{}
        }
    }
    fn select(&mut self,selected:Option<String>){
        self.path_picker.reset();
        self.selected=selected;self.preview=None;self.thumbnails.clear();self.thumbnail_idx=0;self.confirm_delete=false;
        self.path=self.selected.as_deref().map(crate::matrix_media::suggested_path).unwrap_or_default();
    }
    pub fn poll(&mut self,ctx:&egui::Context){
        if self.pending.as_ref().is_some_and(|p|p.at.elapsed()>Duration::from_secs(20)){self.pending=None;self.status="Aucune réponse du serveur.".into();}
        let result=self.transfer.as_ref().map(|t|t.rx.try_recv());
        match result{
            Some(Ok(Ok(path)))=>{self.transfer=None;self.saved=Some(path);self.status="Vidéo enregistrée.".into();}
            Some(Ok(Err(e)))=>{self.transfer=None;self.status=e;}
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.transfer=None;self.status="Téléchargement interrompu.".into();}
            _=>{}
        }
        let result=self.preview_task.as_ref().map(|t|t.rx.try_recv());
        match result{
            Some(Ok(result))=>{
                let task=self.preview_task.take().unwrap();
                if self.visible&&self.selected.as_ref()==Some(&task.id){match result{
                    Ok(Some(p))=>self.preview=Some(ctx.load_texture("recording-preview",egui::ColorImage::from_rgba_unmultiplied(p.size,&p.rgba),egui::TextureOptions::LINEAR)),
                    Ok(None)=>self.status="Aperçu non disponible.".into(),Err(e)=>self.status=e,
                }}
            }
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.preview_task=None;}
            _=>{}
        }
        if self.pending.is_some()||self.transfer.is_some()||self.preview_task.is_some(){ctx.request_repaint_after(Duration::from_millis(200));}
    }
    pub fn ui(&mut self,ctx:&egui::Context,session:&live::Session){
        if !self.visible{self.preview=None;self.path_picker.reset();return;}
        if !self.loaded&&self.pending.is_none()&&self.status.is_empty(){self.request(session,Request::List,PendingKind::List);}
        let mut open=true;let mut selected=self.selected.clone();
        egui::Window::new("Mes enregistrements").id(egui::Id::new("recording-library")).open(&mut open).default_width(510.).show(ctx,|ui|{
            ui.horizontal(|ui|{
                if ui.add_enabled(self.pending.is_none(),egui::Button::new("Actualiser")).clicked(){self.request(session,Request::List,PendingKind::List);}
                if self.pending.is_some(){ui.spinner();}
            });
            ui.small(&self.status);
            egui::ScrollArea::vertical().max_height(240.).show(ui,|ui|{
                for record in &self.rows{
                    if let Some(f)=&record.video_file{
                        let label=format!("{} · {}",if record.timestamp.is_empty(){&f.filename}else{&record.timestamp},
                            f.size.map(|n|format!("{:.1} Mio",n as f64/1048576.)).unwrap_or_default());
                        ui.selectable_value(&mut selected,Some(f.filename.clone()),label);
                    }
                }
                if self.loaded&&self.rows.is_empty(){ui.label("Aucun enregistrement.");}
            });
            if selected!=self.selected{self.select(selected);}
            if let Some(row)=self.rows.iter().find(|r|r.video_file.as_ref().is_some_and(|f|Some(&f.filename)==self.selected.as_ref())).cloned(){
                if let Some(f)=row.video_file{
                    ui.separator();ui.strong(&f.filename);
                    if let Some(tex)=&self.preview{let size=tex.size_vec2();ui.image((tex.id(),size*(ui.available_width()/size.x).min(200./size.y).min(1.)));}
                    ui.horizontal_wrapped(|ui|{
                        if ui.add_enabled(self.preview_task.is_none()&&!row.poster_url.is_empty(),egui::Button::new("Aperçu")).clicked(){
                            self.preview_task=Some(preview_task(ctx,f.filename.clone(),row.poster_url.clone()));
                        }
                        if ui.add_enabled(self.pending.is_none()&&self.preview_task.is_none()&&!row.base_filename.is_empty(),egui::Button::new("Vignettes")).clicked(){
                            self.request(session,Request::Thumbnails(row.base_filename),PendingKind::Thumbnails(f.filename.clone()));
                        }
                    });
                    if self.thumbnails.len()>1{
                        if ui.add_enabled(self.preview_task.is_none(),egui::Slider::new(&mut self.thumbnail_idx,0..=self.thumbnails.len()-1).text("Aperçu temporel")).changed(){
                            self.preview_task=Some(preview_task(ctx,f.filename.clone(),self.thumbnails[self.thumbnail_idx].clone()));
                        }
                    }
                    ui.label("Chemin de téléchargement");
                    if let Some(error)=self.path_picker.path_field(ui,&mut self.path,crate::dialog::Mode::Save,"Enregistrer la vidéo",&f.filename){self.status=error;}
                    if ui.add_enabled(!self.path_picker.pending()&&self.pending.is_none()&&self.transfer.is_none()&&!self.path.trim().is_empty(),egui::Button::new("Télécharger la vidéo")).clicked(){
                        let path=PathBuf::from(self.path.trim());
                        if path.extension().and_then(|e|e.to_str()).is_some_and(|e|e.eq_ignore_ascii_case("mp4")){
                            self.request(session,Request::Signed(f.key),PendingKind::Download(path,f.size));
                        }else{self.status="Conserve l’extension .mp4 de la vidéo.".into();}
                    }
                    if self.confirm_delete{
                        ui.colored_label(egui::Color32::LIGHT_RED,"Supprimer définitivement cet enregistrement ?");
                        ui.horizontal(|ui|{
                            if ui.add_enabled(self.pending.is_none(),egui::Button::new("Confirmer")).clicked(){self.confirm_delete=false;self.request(session,Request::Delete(f.filename.clone()),PendingKind::Delete(f.filename));}
                            if ui.button("Annuler").clicked(){self.confirm_delete=false;}
                        });
                    }else if ui.add_enabled(self.pending.is_none(),egui::Button::new("Supprimer")).clicked(){self.confirm_delete=true;}
                }
            }
            if let Some(t)=&self.transfer{
                let n=t.progress.load(Ordering::Relaxed);
                ui.label(format!("{:.1} Mio téléchargés",n as f64/1048576.));
                if let Some(size)=t.size.filter(|s|*s>0){ui.add(egui::ProgressBar::new((n as f64/size as f64).clamp(0.,1.) as f32).show_percentage());}
                if ui.button("Annuler le téléchargement").clicked(){t.cancel.send_replace(true);}
            }
            if let Some(path)=&self.saved{
                if ui.button("Ouvrir la vidéo enregistrée").clicked(){
                    let result=std::fs::canonicalize(path).ok().and_then(|p|url::Url::from_file_path(p).ok()).ok_or("Fichier indisponible.".to_owned()).and_then(|u|crate::auth::launch(&u));
                    if let Err(e)=result{self.status=e;}
                }
            }
        });
        self.visible=open;
        if !open{self.preview=None;self.thumbnails.clear();}
    }
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn request_scope_and_wire(){
        assert!(!name("../x.mp4"));assert!(name("recording-2026.mp4"));
        assert!(Request::Delete("../x".into()).query().is_none());
        let Some(crate::space::QueryKind::RecordingList(list))=Request::List.query()else{panic!()};
        assert!(list.uuid.is_none());
        let list=ListAnswer{recordings:vec![Recording{video_file:Some(VideoFile{key:"user/file.mp4".into(),filename:"file.mp4".into(),size:Some(12)}),..Default::default()}]};
        let Ok(Reply::List(rows))=Request::List.answer(Some(crate::space::AnswerKind::RecordingList(list)))else{panic!()};
        assert_eq!(rows.len(),1);
    }
}
