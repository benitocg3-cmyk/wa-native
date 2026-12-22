//! Native platform file dialogs, opened only after an explicit button click.
//! Windows uses Win32, macOS AppKit and Linux the XDG desktop portal. File
//! bytes remain handled by the existing bounded upload/download paths.
use eframe::egui;
use std::{future::Future,path::Path,sync::{atomic::{AtomicBool,Ordering},mpsc::{self,Receiver}}};

static ACTIVE:AtomicBool=AtomicBool::new(false);
struct DialogGuard;
impl Drop for DialogGuard{fn drop(&mut self){ACTIVE.store(false,Ordering::Release);}}
#[derive(Clone,Copy)]
pub enum Mode{Open,Save}
#[derive(Default)]
pub struct Picker{
    pending:Option<Receiver<Result<Option<String>,String>>>,
    scope:Option<String>,
}
impl Picker{
    pub fn reset(&mut self){self.pending=None;self.scope=None;}
    pub fn pending(&self)->bool{self.pending.is_some()}
    fn start(&mut self,ctx:&egui::Context,mode:Mode,title:&str,path:&str,scope:&str)->Result<(),String>{
        if self.pending.is_some()||ACTIVE.compare_exchange(false,true,Ordering::AcqRel,Ordering::Relaxed).is_err(){return Err("Une boîte de dialogue est déjà ouverte.".into());}
        let guard=DialogGuard;
        let mut dialog=rfd::AsyncFileDialog::new().set_title(title);
        if !path.trim().is_empty(){
            let path=Path::new(path);
            if let Some(parent)=path.parent().filter(|p|p.is_dir()){dialog=dialog.set_directory(parent);}
            if let Some(name)=path.file_name().and_then(|n|n.to_str()){dialog=dialog.set_file_name(name);}
        }
        let (tx,rx)=mpsc::channel();self.pending=Some(rx);self.scope=Some(scope.to_owned());
        let ctx=ctx.clone();
        // On macOS create the dialog future on the window thread and then wait
        // in a worker; on Linux the Tokio runtime drives the portal connection.
        match mode{
            Mode::Open=>spawn_dialog(dialog.pick_file(),guard,tx,ctx),
            Mode::Save=>spawn_dialog(dialog.save_file(),guard,tx,ctx),
        }
        Ok(())
    }
    /// Applies a result only to the same conversation/document/property that
    /// requested it. Manual paths and drag/drop remain available if a system
    /// dialog backend is unavailable. This never begins a transfer itself.
    pub fn path_field(&mut self,ui:&mut egui::Ui,path:&mut String,mode:Mode,title:&str,scope:&str)->Option<String>{
        if self.scope.as_deref().is_some_and(|old|old!=scope){self.reset();}
        let mut error=None;
        match self.pending.as_ref().map(Receiver::try_recv){
            Some(Ok(result))=>{
                self.reset();
                match result{Ok(Some(selected))=>*path=selected,Ok(None)=>{},Err(e)=>error=Some(e)}
            }
            Some(Err(mpsc::TryRecvError::Disconnected))=>{self.reset();error=Some("Boîte de dialogue interrompue.".into());}
            _=>{}
        }
        ui.horizontal(|ui|{
            ui.add_enabled(!self.pending(),egui::TextEdit::singleline(path).hint_text("Chemin du fichier").desired_width((ui.available_width()-108.).max(60.)).char_limit(4096));
            if ui.add_enabled(!self.pending(),egui::Button::new("Parcourir…")).clicked(){
                if let Err(e)=self.start(ui.ctx(),mode,title,path,scope){error=Some(e);}
            }
        });
        if self.pending(){ui.spinner();}
        error
    }
}
fn spawn_dialog<F>(future:F,guard:DialogGuard,tx:mpsc::Sender<Result<Option<String>,String>>,ctx:egui::Context)
where F:Future<Output=Option<rfd::FileHandle>>+Send+'static{
    std::thread::spawn(move||{
        let _guard=guard;
        let result=tokio::runtime::Builder::new_current_thread().enable_all().build()
            .map_err(|_|"Boîte de dialogue indisponible.".to_owned())
            .and_then(|runtime|match runtime.block_on(future){
                Some(file)=>file.path().to_str().filter(|p|p.len()<=4096).map(|p|Some(p.to_owned())).ok_or("Chemin non pris en charge.".into()),
                None=>Ok(None),
            });
        let _=tx.send(result);ctx.request_repaint();
    });
}
