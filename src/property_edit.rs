//! Native editors for the public WAM discriminated property schemas.
//! Existing fields not represented by controls (including serverData) remain intact.
use eframe::egui;
use serde_json::{Value,json};
const AREAS:&[(&str,&str)]=&[
    ("start","Départ"),("exit","Destination"),("silent","Zone silencieuse"),("focusable","Caméra"),
    ("highlight","Surbrillance"),("openWebsite","Site web"),("openFile","Document"),("playAudio","Son"),
    ("jitsiRoomProperty","Jitsi"),("livekitRoomProperty","Conférence LiveKit"),("speakerMegaphone","Mégaphone émetteur"),
    ("listenerMegaphone","Mégaphone auditeur"),("areaDescriptionProperties","Description"),("restrictedRightsPropertyData","Droits de zone"),
    ("personalAreaPropertyData","Zone personnelle"),("matrixRoomPropertyData","Salon Matrix"),("tooltipPropertyData","Info-bulle"),
    ("maxUsersInAreaPropertyData","Capacité"),("lockableAreaPropertyData","Verrouillage"),
];
const ENTITIES:&[(&str,&str)]=&[
    ("entityDescriptionProperties","Description"),("openWebsite","Site web"),("openFile","Document"),("playAudio","Son"),
    ("jitsiRoomProperty","Jitsi"),("livekitRoomProperty","Conférence LiveKit"),
];
pub fn create(kind:&str)->Value{
    let mut p=match kind{
        "start"=>json!({"isDefault":false}),
        "exit"=>json!({"url":"","areaName":""}),
        "focusable"=>json!({"zoom_margin":0}),
        "highlight"=>json!({"opacity":0.6,"gradientWidth":10,"duration":250,"color":"#000000"}),
        "openWebsite"=>json!({"link":"","newTab":false,"application":"website","trigger":"onaction"}),
        "openFile"=>json!({"link":null,"name":null,"trigger":"onaction"}),
        "playAudio"=>json!({"audioLink":"","volume":1.0,"playForAllUsers":false}),
        "jitsiRoomProperty"=>json!({"roomName":"","jitsiRoomConfig":{"startWithAudioMuted":true,"startWithVideoMuted":true}}),
        "livekitRoomProperty"=>json!({"roomName":"","livekitRoomConfig":{"startWithAudioMuted":true,"startWithVideoMuted":true,"disableChat":false,"raiseHandEnabled":true}}),
        "speakerMegaphone"=>json!({"name":"","chatEnabled":false,"seeAttendees":false}),
        "listenerMegaphone"=>json!({"speakerZoneName":"","chatEnabled":false,"allowTalking":false,"raiseHandEnabled":true}),
        "areaDescriptionProperties"|"entityDescriptionProperties"=>json!({"description":"","searchable":false}),
        "restrictedRightsPropertyData"=>json!({"readTags":[],"writeTags":[]}),
        "personalAreaPropertyData"=>json!({"accessClaimMode":"dynamic","allowedTags":[],"ownerId":null}),
        "matrixRoomPropertyData"=>json!({"displayName":"","shouldOpenAutomatically":false}),
        "tooltipPropertyData"=>json!({"content":"","duration":5000}),
        "maxUsersInAreaPropertyData"=>json!({"maxUsers":10}),
        "lockableAreaPropertyData"=>json!({"allowedTags":[]}),
        _=>json!({}),
    };
    p["type"]=json!(kind);p["id"]=json!(uuid::Uuid::new_v4().to_string());p
}
fn string(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str,multi:bool){
    let mut value=p.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    ui.label(label);
    let response=if multi{ui.add(egui::TextEdit::multiline(&mut value).desired_rows(3))}else{ui.text_edit_singleline(&mut value)};
    if response.changed(){p[key]=json!(value.chars().take(4096).collect::<String>());}
}
fn flag(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str,default:bool){
    let mut value=p.get(key).and_then(Value::as_bool).unwrap_or(default);
    if ui.checkbox(&mut value,label).changed(){p[key]=json!(value);}
}
fn number(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str,default:f64,min:f64,max:f64){
    let mut value=p.get(key).and_then(Value::as_f64).unwrap_or(default);
    ui.horizontal(|ui|{
        ui.label(label);
        if ui.add(egui::DragValue::new(&mut value).range(min..=max).speed(if max<=1.{0.01}else{1.})).changed(){p[key]=json!(value);}
    });
}
fn optional_number(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str,default:f64,max:f64){
    let mut active=p.get(key).and_then(Value::as_f64).is_some();
    if ui.checkbox(&mut active,label).changed(){p[key]=if active{json!(default)}else{Value::Null};}
    if active{number(ui,p,key,"",default,0.,max);}
}
fn choice(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str,default:&str,options:&[(&str,&str)]){
    let mut value=p.get(key).and_then(Value::as_str).unwrap_or(default).to_owned();
    let before=value.clone();
    egui::ComboBox::from_id_salt(key).selected_text(options.iter().find(|(k,_)|*k==value.as_str()).map(|(_,n)|*n).unwrap_or(value.as_str())).show_ui(ui,|ui|{
        for (k,name) in options{ui.selectable_value(&mut value,(*k).to_owned(),*name);}
    });
    ui.small(label);
    if before!=value{p[key]=json!(value);}
}
fn tags(ui:&mut egui::Ui,p:&mut Value,key:&str,label:&str){
    let mut value=p.get(key).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ");
    ui.label(label);
    if ui.text_edit_singleline(&mut value).changed(){p[key]=json!(value.split(',').map(str::trim).filter(|s|!s.is_empty()).take(128).map(|s|s.chars().take(128).collect::<String>()).collect::<Vec<_>>());}
}
fn trigger(ui:&mut egui::Ui,p:&mut Value){
    choice(ui,p,"trigger","Déclenchement","onaction",&[("onenter","Entrée dans la zone"),("onaction","Action"),("onicon","Icône")]);
    string(ui,p,"triggerMessage","Message d’action",false);
}
fn config(ui:&mut egui::Ui,p:&mut Value,key:&str,livekit:bool){
    let mut cfg=p.get(key).cloned().filter(Value::is_object).unwrap_or_else(||json!({"startWithAudioMuted":true,"startWithVideoMuted":true}));
    let before=cfg.clone();
    flag(ui,&mut cfg,"startWithAudioMuted","Micro coupé à l’entrée",true);
    flag(ui,&mut cfg,"startWithVideoMuted","Caméra coupée à l’entrée",true);
    if livekit{flag(ui,&mut cfg,"disableChat","Désactiver le chat",false);flag(ui,&mut cfg,"raiseHandEnabled","Autoriser les demandes de parole",true);}
    if before!=cfg{p[key]=cfg;}
}
fn fields(ui:&mut egui::Ui,p:&mut Value,kind:&str,entity:bool){
    match kind{
        "start"=>flag(ui,p,"isDefault","Départ par défaut",false),
        "exit"=>{string(ui,p,"url","URL du salon",false);string(ui,p,"areaName","Zone d’arrivée",false);}
        "focusable"=>number(ui,p,"zoom_margin","Marge de zoom",0.,0.,4096.),
        "highlight"=>{number(ui,p,"opacity","Opacité",0.6,0.,1.);number(ui,p,"gradientWidth","Largeur du dégradé",10.,0.,4096.);number(ui,p,"duration","Durée (ms)",250.,0.,60000.);string(ui,p,"color","Couleur (hex)",false);}
        "openWebsite"|"openFile"=>{
            string(ui,p,"link","Adresse",false);
            if kind=="openFile"{string(ui,p,"name","Nom du document",false);}else{
                string(ui,p,"application","Application",false);
                flag(ui,p,"allowAPI","Autoriser l’API de scripting",false);
            }
            flag(ui,p,"newTab","Ouvrir séparément",false);flag(ui,p,"closable","Fermable",true);
            flag(ui,p,"hideUrl","Masquer l’adresse",false);
            number(ui,p,"width","Largeur (%)",50.,1.,100.);
            if !entity{trigger(ui,p);}
        }
        "playAudio"=>{
            string(ui,p,"audioLink","Adresse du son",false);number(ui,p,"volume","Volume",1.,0.,1.);
            if entity{flag(ui,p,"playForAllUsers","Diffuser à tous",false);optional_number(ui,p,"audibleRadius","Limiter le rayon sonore",160.,1_000_000.);}
        }
        "jitsiRoomProperty"=>{
            string(ui,p,"roomName","Nom de conférence",false);string(ui,p,"jitsiUrl","Serveur Jitsi (facultatif)",false);
            string(ui,p,"jitsiRoomAdminTag","Tag modérateur",false);flag(ui,p,"noPrefix","Sans préfixe de salle",false);if !entity{trigger(ui,p);}
            config(ui,p,"jitsiRoomConfig",false);
        }
        "livekitRoomProperty"=>{string(ui,p,"roomName","Nom de conférence",false);string(ui,p,"livekitRoomAdminTag","Tag modérateur",false);config(ui,p,"livekitRoomConfig",true);}
        "speakerMegaphone"=>{string(ui,p,"name","Nom du mégaphone",false);flag(ui,p,"chatEnabled","Chat",false);flag(ui,p,"seeAttendees","Afficher les auditeurs",false);}
        "listenerMegaphone"=>{string(ui,p,"speakerZoneName","Nom du mégaphone émetteur",false);flag(ui,p,"chatEnabled","Chat",false);flag(ui,p,"allowTalking","Autoriser la parole",false);flag(ui,p,"raiseHandEnabled","Demandes de parole",true);string(ui,p,"waitingLink","Lien d’attente",false);}
        "areaDescriptionProperties"|"entityDescriptionProperties"=>{string(ui,p,"description","Description",true);flag(ui,p,"searchable","Recherchable",false);}
        "restrictedRightsPropertyData"=>{tags(ui,p,"readTags","Tags de lecture (séparés par virgule)");tags(ui,p,"writeTags","Tags d’écriture");}
        "personalAreaPropertyData"=>{choice(ui,p,"accessClaimMode","Mode d’attribution","dynamic",&[("dynamic","Dynamique"),("static","Statique")]);tags(ui,p,"allowedTags","Tags autorisés");}
        "matrixRoomPropertyData"=>{string(ui,p,"displayName","Nom du salon Matrix",false);flag(ui,p,"shouldOpenAutomatically","Ouvrir automatiquement",false);}
        "tooltipPropertyData"=>{string(ui,p,"content","Contenu",true);number(ui,p,"duration","Durée (ms)",5000.,0.,60000.);}
        "maxUsersInAreaPropertyData"=>optional_number(ui,p,"maxUsers","Limiter la capacité",10.,10000.),
        "lockableAreaPropertyData"=>tags(ui,p,"allowedTags","Tags autorisés à verrouiller"),
        "silent"=>{ui.small("Aucun paramètre.");}
        _=>{ui.small("Propriété conservée sans modification.");}
    }
}
pub fn ui(ui:&mut egui::Ui,properties:&mut Vec<Value>,entity:bool){
    let kinds=if entity{ENTITIES}else{AREAS};
    ui.horizontal(|ui|{
        ui.strong("Propriétés");
        ui.add_enabled_ui(properties.len()<64,|ui|{
            ui.menu_button("Ajouter",|ui|{
                for (kind,label) in kinds{if ui.button(*label).clicked(){properties.push(create(kind));ui.close_menu();}}
            });
        });
    });
    let mut remove=None;
    for (i,p) in properties.iter_mut().enumerate(){
        let kind=p.get("type").and_then(Value::as_str).unwrap_or("inconnu").to_owned();
        let label=kinds.iter().find(|(k,_)|*k==kind.as_str()).map(|(_,n)|*n).unwrap_or(kind.as_str());
        ui.push_id(i,|ui|{ui.collapsing(label,|ui|{
            if p.is_object(){
                if kinds.iter().any(|(k,_)|*k==kind.as_str()){
                    fields(ui,p,&kind,entity);
                    string(ui,p,"buttonLabel","Libellé du bouton",false);
                    flag(ui,p,"hideButtonLabel","Masquer le libellé",false);
                }else{ui.small("Propriété non modifiée ; les données existantes seront conservées.");}
                ui.menu_button("Supprimer cette propriété",|ui|{
                    if ui.button("Confirmer").clicked(){remove=Some(i);ui.close_menu();}
                });
            }
        });});
    }
    if let Some(i)=remove{properties.remove(i);}
}
#[cfg(test)]
mod tests{
    #[test]fn schemas_have_stable_unique_ids(){
        for (kind,_) in super::AREAS.iter().chain(super::ENTITIES){
            let p=super::create(kind);
            assert_eq!(p["type"].as_str(),Some(*kind));assert!(uuid::Uuid::parse_str(p["id"].as_str().unwrap()).is_ok());
        }
    }
}
