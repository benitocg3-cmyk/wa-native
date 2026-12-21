// Independent native bridge: only explicit, serializable application commands.
(() => {
    "use strict";
    const queues = [], listeners = new Map(), callbacks = new Map(), timers = new Map(), requests = new Map();
    const roomState = Object.create(null), playerState = Object.create(null);
    let next = 1, snapshot = {name:"", room:"", tags:[], userId:0, position:{x:0,y:0,direction:2}};
    const safeText = (v, limit=2048) => String(v ?? "").slice(0, limit);
    const fresh = () => String(next++);
    function emit(kind, fields={}) {
        if (queues.length >= 64) throw new Error("Native action queue full");
        const action = {kind, ...fields};
        const encoded = JSON.stringify(action);
        if (encoded.length > 32768) throw new Error("Native action too large");
        queues.push(JSON.parse(encoded));
    }
    function request(kind, fields) {
        if (requests.size >= 64) return Promise.reject(new Error("Too many pending requests"));
        const id = next++;
        return new Promise((resolve,reject) => {
            requests.set(id,{resolve,reject,deadline:Date.now()+15000});
            try {emit(kind,{...fields,request:id});}
            catch (err) {requests.delete(id);reject(err);}
        });
    }
    function observable(key) {
        return Object.freeze({subscribe(fn) {
            if (typeof fn !== "function") throw new TypeError("Expected callback");
            if (listeners.size >= 512 && !listeners.has(key)) throw new Error("Too many event types");
            let entries = listeners.get(key);
            if (!entries) listeners.set(key,entries=new Set());
            if (entries.size >= 32) throw new Error("Too many subscribers");
            entries.add(fn);
            return {unsubscribe(){entries.delete(fn);if(!entries.size)listeners.delete(key);}};
        }});
    }
    function dispatch(key,value) {
        for(const fn of [...(listeners.get(key) || [])]) {
            try {const promise=fn(value);if(promise && typeof promise.catch==="function")promise.catch(err=>{try{emit("log",{message:safeText(err,300)})}catch{}});}
            catch (err) {try{emit("log",{message:safeText(err,300)})}catch{}}
        }
    }
    function stateProxy(state,player) {
        function save(name,value,options={}) {
            name=safeText(name,256);
            return request("variable",{name,value:value===undefined?null:value,player,public:options.public===true,persist:options.persist===true,scope:options.scope==="world"?1:0}).then(() => {
                state[name]=value;dispatch((player?"playerVar:":"var:")+name,value);
            });
        }
        const methods={saveVariable:save,loadVariable:name=>state[String(name)],onVariableChange:name=>observable((player?"playerVar:":"var:")+String(name))};
        return new Proxy(Object.create(null), {
            get(_,key) {return typeof key==="string"?(Object.prototype.hasOwnProperty.call(methods,key)?methods[key]:state[key]):undefined;},
            set(_,key,value) {if(typeof key!=="string")return false;save(key,value).catch(err=>{try{emit("log",{message:safeText(err,300)})}catch{}});return true;}
        });
    }
    function button(label, fn) {
        if(typeof fn!=="function") throw new TypeError("Expected button callback");
        if(callbacks.size>=128)throw new Error("Too many UI callbacks");
        const id=fresh();callbacks.set(id,fn);
        return {id,label:safeText(label,160)};
    }
    function popup(target,message,buttons=[]) {
        const id=fresh(), items=Array.isArray(buttons)?buttons.slice(0,8):[];
        const specs=items.map(b=>button(b.label,b.callback));
        emit("panel",{id,title:safeText(target,160),message:safeText(message),buttons:specs});
        const handle={close(){for(const b of specs)callbacks.delete(b.id);emit("remove",{id});}};
        return handle;
    }
    function action(spec) {
        const id=fresh(), b=button(spec.type==="warning"?"Confirmer":"Interagir",spec.callback);
        emit("panel",{id,title:"",message:safeText(spec.message),buttons:[b]});
        return {remove(){callbacks.delete(b.id);emit("remove",{id});}};
    }
    function setupTimer(fn,delay,repeat,args){
        if(typeof fn!=="function")throw new TypeError("Expected timer callback");
        if(timers.size>=128)throw new Error("Too many timers");
        const id=next++, ms=Math.max(16,Math.min(86400000,Number(delay)||0));
        timers.set(id,{fn,args,ms,repeat,due:Date.now()+ms});
        return id;
    }
    globalThis.setTimeout=(fn,delay,...args)=>setupTimer(fn,delay,false,args);
    globalThis.setInterval=(fn,delay,...args)=>setupTimer(fn,delay,true,args);
    globalThis.clearTimeout=globalThis.clearInterval=id=>timers.delete(id);
    globalThis.console=Object.freeze({
        log:(...v)=>emit("log",{message:v.map(e=>safeText(e,300)).join(" ").slice(0,1000)}),
        warn:(...v)=>emit("log",{message:v.map(e=>safeText(e,300)).join(" ").slice(0,1000)}),
        error:(...v)=>emit("log",{message:v.map(e=>safeText(e,300)).join(" ").slice(0,1000)})
    });
    const room = {
        get id(){return snapshot.room;},
        get mapURL(){return snapshot.mapUrl;},
        area:{onEnter:name=>observable("enter:"+String(name)),onLeave:name=>observable("leave:"+String(name))},
        onEnterZone:name=>observable("enter:"+String(name)),
        onLeaveZone:name=>observable("leave:"+String(name)),
        onEnterLayer:name=>observable("layerEnter:"+String(name)),
        onLeaveLayer:name=>observable("layerLeave:"+String(name)),
        showLayer:name=>emit("layer",{name:safeText(name,256),visible:true}),
        hideLayer:name=>emit("layer",{name:safeText(name,256),visible:false}),
        getTiledMap:()=>Promise.reject(new Error("Raw Tiled document unavailable in native runtime"))
    };
    const player = {
        get name(){return snapshot.name;}, get id(){return snapshot.uuid;},
        get playerId(){return snapshot.userId;},get tags(){return [...snapshot.tags];},
        get isLogged(){return !!snapshot.logged;},get position(){return {...snapshot.position};},
        getPosition:()=>Promise.resolve({...snapshot.position}),
        onPlayerMove:fn=>observable("move").subscribe(fn),
        state:stateProxy(playerState,true),
        teleport:(x,y)=>request("move",{x:Number(x),y:Number(y),teleport:true}),
        moveTo:(x,y)=>request("move",{x:Number(x),y:Number(y),teleport:false}),
        setOutlineColor:(r,g,b)=>emit("outline",{r:Number(r),g:Number(g),b:Number(b)}),
        removeOutlineColor:()=>emit("outline",{remove:true})
    };
    globalThis.WA = Object.freeze({
        onInit:()=>Promise.resolve(),
        player,room,state:stateProxy(roomState,false),
        event:{on:name=>observable("event:"+String(name)),
            broadcast:(name,data)=>request("event",{name:safeText(name,256),data,targets:[]}),
            send:(name,data,targets)=>request("event",{name:safeText(name,256),data,targets:Array.isArray(targets)?targets.slice(0,64):[targets]})},
        chat:{sendChatMessage:(message,author)=>emit("message",{message:safeText(message),author:safeText(author,100)}),
            onChatMessage:fn=>observable("chat").subscribe(fn)},
        ui:{openPopup:popup,displayActionMessage:action},
        nav:{goToRoom:url=>emit("navigate",{url:safeText(url,2048),external:false}),
            openTab:url=>emit("navigate",{url:safeText(url,2048),external:true}),
            goToPage:url=>emit("navigate",{url:safeText(url,2048),external:true})}
    });
    // These functions are used only by the Rust host. No filesystem, network, DOM
    // or authentication credentials are supplied to this JavaScript context.
    globalThis.__waSnapshot=s=>{
        snapshot=s;
        for(const [key,value] of Object.entries(s.variables||{}))roomState[key]=value;
        for(const [key,value] of Object.entries(s.playerVariables||{}))playerState[key]=value;
    };
    globalThis.__waDispatch=(kind,value)=>{
        if(kind==="move")snapshot.position=value;
        if(kind==="var") {roomState[value.name]=value.value;dispatch("var:"+value.name,value.value);return;}
        if(kind==="playerVar") {playerState[value.name]=value.value;dispatch("playerVar:"+value.name,value.value);return;}
        if(kind==="reply") {const req=requests.get(value.request);if(req){requests.delete(value.request);if(value.ok)req.resolve();else req.reject(new Error("Request rejected"));}return;}
        if(kind==="button") {const fn=callbacks.get(value);if(fn){try{fn();}catch(err){emit("log",{message:safeText(err,300)});}}return;}
        dispatch(kind,value);
    };
    globalThis.__waTick=now=>{
        let count=0;
        for(const [id,t] of timers){
            if(t.due<=now && count++<32){
                if(t.repeat)t.due=now+t.ms;else timers.delete(id);
                try{t.fn(...t.args);}catch(err){emit("log",{message:safeText(err,300)});}
            }
        }
        for(const [id,r] of requests){if(r.deadline<=now){requests.delete(id);r.reject(new Error("Request timed out"));}}
    };
    globalThis.__waDrain=()=>queues.splice(0,queues.length);
})();
