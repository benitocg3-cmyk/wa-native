//! A bounded, DOM-free JavaScript runtime for map scripts. No browser process.
use eframe::egui;
use prost_types::{value::Kind, ListValue, Struct, Value as WireValue};
use rquickjs::{Context, Ctx, Error, Module, Runtime, loader::{ImportAttributes, Loader, Resolver}, module::Declared};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{cell::RefCell, collections::{BTreeMap,BTreeSet,VecDeque}, io::Read, rc::Rc,
    sync::{Arc,atomic::{AtomicBool,AtomicU64,Ordering},mpsc}, time::{Duration,Instant,SystemTime,UNIX_EPOCH}};
use url::Url;

const LIMIT:usize=512*1024;
const TOTAL:usize=4*1024*1024;
const MAX_MODULES:usize=32;
#[derive(Clone)]
struct Policy{base:Url}
impl Policy{
    fn resolve(&self,base:&str,name:&str)->Option<Url>{
        if name.len()>2048{return None;}
        let base=Url::parse(base).ok()?;
        let mut u=base.join(name).ok()?;
        u.set_fragment(None);
        if u.query().is_some()||crate::network::validated_url(u.as_str()).is_err(){return None;}
        let approved=u.scheme()=="https" && u.port().is_none() && match u.host_str(){
            Some("cdn.jsdelivr.net")=>u.path().starts_with("/npm/@workadventure/"),
            Some("unpkg.com")=>u.path().starts_with("/@workadventure/"),
            _=>false,
        };
        (u.origin()==self.base.origin()||approved).then_some(u)
    }
}
impl Resolver for Policy {
    fn resolve<'js>(&mut self,_:&Ctx<'js>,base:&str,name:&str,_:Option<ImportAttributes<'js>>)->rquickjs::Result<String>{
        // Bare package names and Node builtins are not resolved as browser modules.
        if !(name.starts_with("./")||name.starts_with("../")||name.starts_with('/')||name.starts_with("https://")){
            return Err(Error::new_resolving(base,name));
        }
        Policy::resolve(self,base,name).map(|u|u.to_string()).ok_or_else(||Error::new_resolving(base,name))
    }
}
#[derive(Default)]
struct Budget{bytes:usize,count:usize}
struct Source{
    policy:Policy, client:reqwest::blocking::Client, budget:Rc<RefCell<Budget>>,
    cancel:Arc<AtomicBool>, until:Instant,
}
impl Source{
    fn read(&self,url:&str)->Result<Vec<u8>,String>{
        if self.cancel.load(Ordering::Relaxed)||Instant::now()>self.until{return Err("Chargement de scripts interrompu.".into());}
        let validated=self.policy.resolve(self.policy.base.as_str(),url).ok_or("Origine de script refusée.")?;
        let limit={
            let mut b=self.budget.borrow_mut();
            if b.count>=MAX_MODULES||b.bytes>=TOTAL{return Err("Budget des modules atteint.".into());}
            b.count+=1;LIMIT.min(TOTAL-b.bytes)
        };
        let response=self.client.get(validated).send().map_err(|_|"Script inaccessible.")?
            .error_for_status().map_err(|_|"Script HTTP inaccessible.")?;
        if response.content_length().is_some_and(|n|n>limit as u64){return Err("Script trop volumineux.".into());}
        let mut data=Vec::new();
        response.take(limit as u64+1).read_to_end(&mut data).map_err(|_|"Lecture du script impossible.")?;
        if data.len()>limit{return Err("Script trop volumineux.".into());}
        self.budget.borrow_mut().bytes+=data.len();
        Ok(data)
    }
}
impl Loader for Source {
    fn load<'js>(&mut self,ctx:&Ctx<'js>,name:&str,_:Option<ImportAttributes<'js>>)->rquickjs::Result<Module<'js,Declared>>{
        let data=self.read(name).map_err(|m|Error::new_loading_message(name,m))?;
        Module::declare(ctx.clone(),name.as_bytes(),data)
    }
}
#[derive(Debug,Deserialize)]
pub struct Button{id:String,label:String}
#[derive(Debug,Deserialize)]
#[serde(tag="kind",rename_all="camelCase")]
pub enum Action{
    Variable{request:u64,name:String,value:Value,player:bool,public:bool,persist:bool,scope:i32,#[serde(default)]ttl:Option<i32>},
    Event{request:u64,name:String,#[serde(default)]data:Value,targets:Vec<i32>},
    Panel{id:String,title:String,message:String,buttons:Vec<Button>},
    Remove{id:String},
    Message{message:String,author:String,#[serde(default)]bubble:bool},
    Status{status:String},
    Log{message:String},
    Navigate{url:String,external:bool},
    Layer{name:String,visible:bool},
    Move{request:u64,x:f64,y:f64,teleport:bool,#[serde(default)]speed:Option<f64>},
    Outline{#[serde(default)]r:f64,#[serde(default)]g:f64,#[serde(default)]b:f64,#[serde(default)]remove:bool},
}
fn drain(ctx:&Ctx<'_>)->rquickjs::Result<Vec<Action>>{
    ctx.drain_jobs().map_err(|_|Error::Exception)?;
    let s:String=ctx.eval("JSON.stringify(__waDrain())")?;
    if s.len()>256*1024{return Err(Error::new_from_js_message("script","native actions","budget exceeded"));}
    let v:Vec<Value>=serde_json::from_str(&s).unwrap_or_default();
    Ok(v.into_iter().take(64).filter_map(|v|serde_json::from_value(v).ok()).collect())
}
enum Notice{Actions(Vec<Action>),Status(String)}
struct Worker{tx:mpsc::SyncSender<(String,Value)>,rx:mpsc::Receiver<Notice>,cancel:Arc<AtomicBool>}
impl Drop for Worker{fn drop(&mut self){self.cancel.store(true,Ordering::Relaxed);}}
fn notify(tx:&mpsc::SyncSender<Notice>,ctx:&egui::Context,n:Notice)->bool{
    if tx.try_send(n).is_ok(){ctx.request_repaint();true}else{false}
}
fn now_ms()->u64{SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64}
fn run(refs:Vec<String>,classic:bool,base:Url,raw_map:Option<Arc<str>>,snapshot:Value,cancel:Arc<AtomicBool>,rx:mpsc::Receiver<(String,Value)>,tx:mpsc::SyncSender<Notice>,ui:egui::Context){
    let result=(||->Result<(),String>{
        let runtime=Runtime::new().map_err(|_|"Initialisation JavaScript impossible.")?;
        runtime.set_memory_limit(24*1024*1024);
        runtime.set_max_stack_size(512*1024);
        let origin=Instant::now();
        let checkpoint=Arc::new(AtomicU64::new(12_000));
        let interrupt_cancel=cancel.clone();let irq=checkpoint.clone();
        runtime.set_interrupt_handler(Some(Box::new(move||interrupt_cancel.load(Ordering::Relaxed)||origin.elapsed().as_millis()>irq.load(Ordering::Relaxed) as u128)));
        let client=reqwest::blocking::Client::builder().connect_timeout(Duration::from_secs(2)).timeout(Duration::from_secs(4))
            .redirect(reqwest::redirect::Policy::none()).build().map_err(|_|"Transport des scripts impossible.")?;
        let budget=Rc::new(RefCell::new(Budget::default()));
        let policy=Policy{base:base.clone()};
        let until=Instant::now()+Duration::from_secs(12);
        let root=Source{policy:policy.clone(),client:client.clone(),budget:budget.clone(),cancel:cancel.clone(),until};
        runtime.set_loader(policy.clone(),Source{policy:policy.clone(),client,budget,cancel:cancel.clone(),until});
        let context=Context::full(&runtime).map_err(|_|"Contexte JavaScript impossible.")?;
        let failures=context.with(|ctx|->Result<usize,String>{
            if let Some(raw)=raw_map.as_deref(){ctx.globals().set("__waTiledJson",raw).map_err(|_|"Carte trop volumineuse pour le moteur de scripts.")?;}
            ctx.eval::<(),_>(include_str!("script_api.js")).map_err(|_|"API native JavaScript invalide.")?;
            ctx.eval::<(),_>(format!("__waSnapshot(JSON.parse({}))",serde_json::to_string(&snapshot.to_string()).unwrap_or_default())).map_err(|_|"État initial du script invalide.")?;
            let mut failures=0;
            for reference in refs{
                if cancel.load(Ordering::Relaxed)||Instant::now()>until{failures+=1;break;}
                let Some(url)=policy.resolve(base.as_str(),&reference) else{failures+=1;continue};
                let Ok(source)=root.read(url.as_str()) else{failures+=1;continue};
                let ok=if classic{ctx.eval::<(),_>(source).is_ok()}else{
                    match Module::evaluate(ctx.clone(),url.as_str().as_bytes(),source){
                        Ok(promise)=>ctx.drain_jobs().is_ok()&&!matches!(promise.result::<()>(),Some(Err(_))),
                        Err(_)=>false,
                    }
                };
                if !ok{failures+=1;let _=ctx.catch();}
                if let Ok(actions)=drain(&ctx){if !actions.is_empty()&&!notify(&tx,&ui,Notice::Actions(actions)){return Err("File des scripts saturée.".into());}}
            }
            Ok(failures)
        })?;
        let _=notify(&tx,&ui,Notice::Status(if failures==0{"Scripts de carte actifs".into()}else{format!("{failures} script(s) non chargés ou incompatibles")}));
        while !cancel.load(Ordering::Relaxed){
            let mut inputs=Vec::new();
            match rx.recv_timeout(Duration::from_millis(75)){
                Ok(event)=>inputs.push(event),
                Err(mpsc::RecvTimeoutError::Disconnected)=>break,
                Err(mpsc::RecvTimeoutError::Timeout)=>{},
            }
            inputs.extend(rx.try_iter().take(15));
            checkpoint.store(origin.elapsed().as_millis() as u64+75,Ordering::Relaxed);
            let actions=context.with(|ctx|->rquickjs::Result<Vec<Action>>{
                for (event,data) in inputs{
                    let event=serde_json::to_string(&event).unwrap_or_default();
                    let data=serde_json::to_string(&data.to_string()).unwrap_or_default();
                    ctx.eval::<(),_>(format!("__waDispatch({event},JSON.parse({data}))"))?;
                }
                ctx.eval::<(),_>(format!("__waTick({})",now_ms()))?;
                drain(&ctx)
            }).map_err(|_|"Script interrompu : erreur, mémoire ou temps CPU dépassé.")?;
            if !actions.is_empty()&&!notify(&tx,&ui,Notice::Actions(actions)){return Err("File des scripts saturée.".into());}
        }
        Ok(())
    })();
    if let Err(e)=result{let _=notify(&tx,&ui,Notice::Status(e));}
}
pub fn public_url(raw:&str)->String{
    if let Ok(mut u)=crate::network::validated_url(raw){u.set_query(None);u.set_fragment(None);u.to_string()}else{String::new()}
}
pub fn values(vars:Vec<crate::protocol::Variable>)->Value{
    Value::Object(vars.into_iter().take(1024).filter(|v|v.name.len()<=256&&v.value.len()<=32768)
        .filter_map(|v|serde_json::from_str(&v.value).ok().map(|value|(v.name,value))).collect())
}
pub fn to_wire(value:&Value)->Option<WireValue>{fn convert(v:&Value,d:u8)->Option<WireValue>{
    if d>16{return None;}
    Some(WireValue{kind:Some(match v{
        Value::Null=>Kind::NullValue(0),Value::Bool(b)=>Kind::BoolValue(*b),
        Value::Number(n)=>Kind::NumberValue(n.as_f64()?),Value::String(s) if s.len()<=32768=>Kind::StringValue(s.clone()),
        Value::Array(a) if a.len()<=128=>Kind::ListValue(ListValue{values:a.iter().map(|v|convert(v,d+1)).collect::<Option<_>>()?}),
        Value::Object(o) if o.len()<=128=>Kind::StructValue(Struct{fields:o.iter().map(|(k,v)|Some((k.clone(),convert(v,d+1)?))).collect::<Option<_>>()?}),
        _=>return None,
    })})
}if value.to_string().len()>32768{return None;}convert(value,0)}
pub fn from_wire(value:Option<WireValue>)->Value{fn convert(v:WireValue,d:u8)->Value{
    if d>16{return Value::Null;}
    match v.kind{
        Some(Kind::StringValue(s))=>Value::String(s.chars().take(32768).collect()),
        Some(Kind::NumberValue(n))=>json!(n),Some(Kind::BoolValue(b))=>json!(b),
        Some(Kind::ListValue(a))=>Value::Array(a.values.into_iter().take(128).map(|v|convert(v,d+1)).collect()),
        Some(Kind::StructValue(o))=>Value::Object(o.fields.into_iter().take(128).map(|(k,v)|(k,convert(v,d+1))).collect()),
        _=>Value::Null,
    }
}value.map(|v|convert(v,0)).unwrap_or(Value::Null)}
#[derive(Default)]
pub struct Host{
    worker:Option<Worker>,pub tags:Vec<String>, status:String,
    panels:BTreeMap<String,(String,String,Vec<Button>)>,messages:VecDeque<String>,links:VecDeque<Url>,
    areas:BTreeSet<String>,layers:BTreeSet<String>,position:Option<(i32,i32,i32,bool)>,
}
impl Host{
    pub fn clear(&mut self){*self=Self::default();}
    pub fn start(&mut self,refs:&[String],classic:bool,base:&str,raw_map:Option<Arc<str>>,snapshot:Value,ctx:&egui::Context){
        self.worker=None;self.panels.clear();self.messages.clear();self.links.clear();self.areas.clear();self.layers.clear();self.position=None;self.status.clear();
        if refs.is_empty(){return;}
        let Ok(base)=crate::network::validated_url(base) else{return};
        let refs=refs.iter().take(16).cloned().collect();
        let (tx,rx)=mpsc::sync_channel(64);let (out,inbox)=mpsc::sync_channel(32);
        let cancel=Arc::new(AtomicBool::new(false));let c=cancel.clone();let ui=ctx.clone();
        self.status="Chargement des scripts de carte…".into();
        self.worker=Some(Worker{tx,rx:inbox,cancel});
        std::thread::spawn(move||run(refs,classic,base,raw_map,snapshot,c,rx,out,ui));
    }
    pub fn dispatch(&self,event:&str,data:Value){
        if let Some(w)=&self.worker{
            if event.len()<=512&&data.to_string().len()<=65536{let _=w.tx.try_send((event.to_owned(),data));}
        }
    }
    pub fn reply(&self,request:u64,ok:bool){self.dispatch("reply",json!({"request":request,"ok":ok}));}
    pub fn move_result(&self,request:u64,pos:crate::protocol::Position,cancelled:bool){self.dispatch("reply",json!({"request":request,"ok":true,"result":{"x":pos.x,"y":pos.y,"cancelled":cancelled}}));}
    pub fn position(&mut self,pos:crate::protocol::Position,areas:BTreeSet<String>,layers:BTreeSet<String>){
        if self.worker.is_none(){return;}
        let reason=if self.position.is_none(){"initial"}else{"move"};
        let p=(pos.x,pos.y,pos.direction,pos.moving);
        if self.position!=Some(p){
            let direction=match pos.direction{0=>"up",1=>"right",2=>"down",_=>"left"};
            let old=self.position.map(|p|(p.0,p.1));
            self.dispatch("move",json!({"x":pos.x,"y":pos.y,"direction":direction,"moving":pos.moving,"oldX":old.map(|p|p.0),"oldY":old.map(|p|p.1)}));
            self.position=Some(p);
        }
        for area in self.areas.difference(&areas){self.dispatch(&format!("leave:{area}"),json!({"reason":"move"}));}
        for area in areas.difference(&self.areas){self.dispatch(&format!("enter:{area}"),json!({"reason":reason}));}
        for layer in self.layers.difference(&layers){self.dispatch(&format!("layerLeave:{layer}"),json!({"reason":"move"}));}
        for layer in layers.difference(&self.layers){self.dispatch(&format!("layerEnter:{layer}"),json!({"reason":reason}));}
        self.areas=areas;self.layers=layers;
    }
    pub fn poll(&mut self)->Vec<Action>{
        let mut actions=vec![];
        if let Some(worker)=&self.worker{
            for notice in worker.rx.try_iter().take(16){match notice{Notice::Actions(a)=>actions.extend(a),Notice::Status(s)=>self.status=s}}
        }
        actions
    }
    pub fn local(&mut self,action:Action){
        match action{
            Action::Panel{id,title,message,buttons} if self.panels.len()<32&&id.len()<=32=>{
                self.panels.insert(id,(title.chars().take(160).collect(),message.chars().take(2048).collect(),
                    buttons.into_iter().take(8).filter(|b|b.id.len()<=32&&b.label.len()<=640).collect()));
            }
            Action::Remove{id}=>{self.panels.remove(&id);}
            Action::Message{message,author,..}=>{if self.messages.len()>=20{self.messages.pop_front();}self.messages.push_back(format!("{} : {}",author.chars().take(100).collect::<String>(),message.chars().take(2048).collect::<String>()));}
            Action::Log{message}=>{self.status=format!("Script : {}",message.chars().take(300).collect::<String>());}
            _=>{}
        }
    }
    pub fn link(&mut self,u:Url){if self.links.len()<8&&!self.links.contains(&u){self.links.push_back(u);}}
    pub fn ui(&mut self,ctx:&egui::Context){
        if self.worker.is_none(){return;}
        if !self.panels.is_empty()||!self.links.is_empty()||!self.messages.is_empty(){
            egui::Window::new("Interactions de la carte").id(egui::Id::new("native-map-scripts")).default_width(340.).show(ctx,|ui|{
                egui::ScrollArea::vertical().max_height(380.).show(ui,|ui|{
                    let mut remove=vec![];
                    for (id,(title,message,buttons)) in &self.panels{
                        ui.separator();if !title.is_empty(){ui.strong(title);}ui.label(message);
                        for b in buttons{if ui.button(&b.label).clicked(){self.dispatch("button",json!(b.id));}}
                        if ui.small_button("Fermer").clicked(){remove.push(id.clone());}
                    }
                    for id in remove{self.panels.remove(&id);}
                    for m in &self.messages{ui.label(m);}
                    if let Some(link)=self.links.front().cloned(){
                        ui.separator();ui.label(format!("Lien proposé par la carte : {}",link.host_str().unwrap_or("")));
                        if ui.button("Ouvrir dans le navigateur système").clicked(){let _=crate::auth::launch(&link);self.links.pop_front();}
                        if ui.button("Ignorer").clicked(){self.links.pop_front();}
                    }
                });
            });
        }
    }
    pub fn status(&self)->&str{&self.status}
}
#[cfg(test)]
mod tests{
    use super::*;
    #[test]fn safe_modules(){
        let p=Policy{base:Url::parse("https://maps.example/room/map.json").unwrap()};
        assert!(p.resolve(p.base.as_str(),"./script.js").is_some());
        assert!(p.resolve(p.base.as_str(),"https://evil.example/x.js").is_none());
        assert!(p.resolve(p.base.as_str(),"file:///etc/passwd").is_none());
        assert!(p.resolve(p.base.as_str(),"https://maps.example/x?token=secret").is_none());
    }
    #[test]fn value_roundtrip(){let value=json!({"name":"é","a":[null,true,42.5]});assert_eq!(from_wire(to_wire(&value)),value);}
    #[test]fn pure_js_bridge(){
        let rt=Runtime::new().unwrap();let context=Context::full(&rt).unwrap();
        context.with(|ctx|{
            ctx.eval::<(),_>(include_str!("script_api.js")).unwrap();
            ctx.eval::<(),_>("WA.room.area.onEnter('zone').subscribe(()=>WA.ui.openPopup('zone','hello',[])); __waDispatch('enter:zone',null);").unwrap();
            assert!(matches!(drain(&ctx).unwrap().as_slice(),[Action::Panel{message,..}] if message=="hello"));
        });
    }
}
