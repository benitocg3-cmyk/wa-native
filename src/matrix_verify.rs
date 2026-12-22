//! Explicit, outbound Matrix self-verification. The SDK owns the cryptography.
//! No trust is established until the user compares both SAS displays and both
//! devices complete the protocol.
use matrix_sdk::{Client,encryption::verification::{SasVerification,VerificationRequest,VerificationRequestState},ruma::events::key::verification::VerificationMethod};
use std::time::{Duration,Instant};
#[derive(Clone,Debug,PartialEq,Eq)]
pub enum View{
    Waiting,Code{decimal:Option<(u16,u16,u16)>,emoji:Option<String>},Confirming,Done,Failed(String),
}
impl View{pub fn active(&self)->bool{matches!(self,Self::Waiting|Self::Code{..}|Self::Confirming)}}
pub enum Action{Start,Confirm,Cancel}
pub struct Flow{request:VerificationRequest,sas:Option<SasVerification>,started:Instant,confirmed:bool,last:View}
impl Flow{
    pub async fn start(client:&Client)->Result<Self,String>{
        let id=client.user_id().ok_or("Compte Matrix absent.")?;
        let identity=client.encryption().get_user_identity(id).await.map_err(|_|"Identité de chiffrement inaccessible.")?
            .ok_or("Aucune identité de chiffrement existante. Utilise la récupération Matrix.")?;
        let request=identity.request_verification_with_methods(vec![VerificationMethod::SasV1]).await
            .map_err(|_|"Impossible de demander la vérification à vos autres appareils.")?;
        Ok(Self{request,sas:None,started:Instant::now(),confirmed:false,last:View::Waiting})
    }
    pub async fn cancel(&self){let _=tokio::time::timeout(Duration::from_secs(8),self.request.cancel()).await;}
    pub async fn confirm(&mut self)->Result<(),String>{
        if self.confirmed{return Ok(());}
        let sas=self.sas.as_ref().filter(|s|s.can_be_presented()).ok_or("Comparaison de codes indisponible.")?;
        tokio::time::timeout(Duration::from_secs(15),sas.confirm()).await.map_err(|_|"Confirmation expirée.")?
            .map_err(|_|"Confirmation refusée.")?;
        self.confirmed=true;Ok(())
    }
    pub async fn step(&mut self)->Option<View>{
        let next=if self.request.is_done(){View::Done}
        else if self.request.is_cancelled(){View::Failed("Vérification annulée par l’un des appareils.".into())}
        else if self.started.elapsed()>Duration::from_secs(240){self.cancel().await;View::Failed("Délai de vérification dépassé.".into())}
        else{
            if self.sas.is_none(){
                match self.request.state(){
                    VerificationRequestState::Ready{their_methods,..}=>{
                        if !their_methods.contains(&VerificationMethod::SasV1){self.cancel().await;return Some(View::Failed("L’autre appareil ne propose pas la vérification SAS.".into()));}
                        match tokio::time::timeout(Duration::from_secs(15),self.request.start_sas()).await{
                            Ok(Ok(sas))=>self.sas=sas,
                            _=>{self.cancel().await;return Some(View::Failed("Impossible de démarrer la comparaison.".into()));}
                        }
                    }
                    VerificationRequestState::Transitioned{verification}=>{
                        if let Some(sas)=verification.sas(){
                            if !sas.we_started()&&!matches!(tokio::time::timeout(Duration::from_secs(15),sas.accept()).await,Ok(Ok(()))){
                                self.cancel().await;return Some(View::Failed("Comparaison refusée.".into()));
                            }
                            self.sas=Some(sas);
                        }else{self.cancel().await;return Some(View::Failed("Méthode de vérification incompatible.".into()));}
                    }
                    _=>{}
                }
            }
            if let Some(sas)=&self.sas{
                if sas.is_done(){View::Done}
                else if sas.is_cancelled(){View::Failed("Comparaison annulée.".into())}
                else if self.confirmed{View::Confirming}
                else if sas.can_be_presented(){
                    let emoji=sas.emoji().map(|list|list.iter().map(|e|format!("{} {}",e.symbol,e.description)).collect::<Vec<_>>().join("   "));
                    let decimal=sas.decimals();
                    if emoji.is_some()||decimal.is_some(){View::Code{decimal,emoji}}else{View::Waiting}
                }else{View::Waiting}
            }else{View::Waiting}
        };
        if next==self.last{None}else{self.last=next.clone();Some(next)}
    }
}
