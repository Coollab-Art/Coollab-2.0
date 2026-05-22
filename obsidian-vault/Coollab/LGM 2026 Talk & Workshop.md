## "An exploration of UI frameworks in 2026", "Choosing a UI technology in 2026"
- Cf [[Dioxus vs Tauri vs Iced]]
- Everybody seems unhappy to some degree with their UI framework. Which made me realize, maybe we just need to accept that no framework is perfect and stick wit one. Just figure out what your biggest requirements are, find a framework that matches those, and accept that their will be problems on other areas. [[Choosing a tech (UI Framework)]]. Every UI framework has big shiny selling points that attract you to them, and problems that you discover after years of working with the framework and make you want to switch framework. I just have to find one whose selling points fit my needs and stick with it and deal with / accept its problems.
- This is for greenfield projects. For projects that have been there for 30 years it's a very different case, you need to make sure it's compatible with the existing code, and ask if it's worth the partial rewrite
	- In my case Coollab is 5 years old, which is already some work, but also I said to myself "I'm 28 and plan on working on this for several decades, so it's worth doing a rewrite now"
	- I considered keeping the existing code (which is entirely C++ and Dear ImGui, which is an amazing library btw, especially for what it was designed for (debug UIs for devs), and also for user-facing UIs it's pretty good. At least that's a comment I often get when presenting Coollab) and plumbing a new UI on top of it, so we're gonna mention a bit the case of brownfield projects
	- But TLDR: I rewrote everything in Rust (and HTML/CSS/JS for the UI)
- Present my big spreadsheet with all the options I considered. One question was: if I use Web for the UI, why not make everything web ? including the engine and the renderer
- What were my needs? Speed of development, while still making great UIs (not being limited in what we can create / integrate whatever the designers design)
- Give context: why I felt the need to change technology: I had some beautiful designs for the nodes menu (show the wireframe in Paint) and I knew it would be hard to write in ImGui, I would have the write the layouting and wrapping myself, as well as optimization, culling and lazy loading images.
	- And also looking forward, the next big steps I wanted to do in the next 2-3 years was mostly UI: making beautiful scene UI, launchpad, timeline, etc.
	- So I was convinced (and still am) that switching technology would save a lot of time in the long term (and I even expect to get my investment back in like 2-3 years)
- It makes it easier to include designers in the project, we can easily implement everything they design in Figma / Penpot
- Performance? Is it true that web tech is always slow? Or it is only when using bad practices? Are frameworks slower than vanilla JS?
	- If yes, Dioxus might be a good compromise, especially with their Blitz renderer
	- Or Iced https://github.com/iced-rs/iced
	- [[UI Performance]]
- Problem with tauri: you have to keep state in sync between back and front. I guess Tauri is more designed to have your state in js in the frontend, and only use the rust backend for heavy computations via command, and the rust doesn't know about the state at all
- There is a bit of boilerplate you have to write all the time to communicate between front and back, some of your data types will be duplicated in Rust and JS and you have to keep them in sync
- One of my concerns was the mix between native rendering and the UI Webview. Endend up working very easily and nicely (explain the trick with the transparent window)
- Mention other modern UI frameworks in C++ / rust (yew/leptos/dioxus, and some that are not based on web tech?) It's true that I didn't really consider them (in C++ i did ImGui x Clay, but in rust all of them were web based since if i rewrite everything i might as well choose the best, which I think is web, but maybe I didn't dig enough ? Maybe egui is nice? But maybe not mature enough? not all the features i need, just like clay?)
- Graphite have an interesting architecture: they specify widgets/layouts in Rust, and then render this list of widgets with Svelte: https://graphite.art/volunteer/guide/codebase-overview/
- In the era of AI, probably the ease of use of a framework has less importance, and the performance/robustness gains in value, which might make me move away from HTML/CSS?

#### Tauri vs Dioxus vs Iced, big pros and big cons

Tauri:
- ✅Big ecosystem of web libraries, can use any framework you want. For example for me for the nodes graph it would have been nice to reuse an existing library, and same for splitting the view into resizable panels. But for most things Dioxus already has a good base library of components. It's just that big custom UIs you will have to do manually
- ✅Allows [[Custom UI for nodes with HTML, CSS]] (and for plugins too) (TODO how much of a security problem is this?) 
Dioxus:
- ✅No duplication of the codebase between back and front, and no need to sync state between the two
- ✅Can easily, and with zero perf cost, use wgpu Textures (for the preview, the thumbnails of scenes and nodes, the gradient texture of the color ramp, etc.). If you only need one preview rect, then Tauri is okay, but it's a hack and gets complicated if you have many thumbnails, etc. Also make it annoying to have to specify backgrounds everywhere since the default one is transparent. Could cause bugs.
- ❌ Young, there is a risk that the project gets discontinued. Whereas Tauri relies on existing UI frameworks (Svelte, etc.) so they don't have quite as much work to do as so the risk is much lower.
Iced:
 - ❌Everybody already knows HTML/CSS, and you can do anything in these languages (accessibility, inspect the tree, etc.)
 - ✅Maybe a nicer API than HTML/CSS? 

## Structure of the talk

This will basically be the story of my reflections as I considered a big rewrite, and which UI framework to use.

Hi ! Hello everyone, and thank you. I'm really happy to be here, LGM is an amazing conference, I'm having a blast each time I come meeting all of you. So I want to thank all the people who helped make it happen, especially Lasse, and all the other.

Anyways, my name is Jules and I am the maintainer of Coollab, and as you might have seen in the State of LGM presentation, we started working on a v2. In this talk I want to focus on the UI side of things, which was one of the like 2 or 3 big reasons that made me want to do a complete rewrite from scratch, and then I want share my experience of the past few months that I have spent exploring various UI frameworks and wondering what the best would be for us. As a bit of a spoiler I can say one thing: there is no perfect solution, each approach has its big pros, and it's big cons, and you have to decide which tradeoff is the best for your specific use case of your project. So that was the teaser, now let's start from the beginning of the story:

- Where I started from: C++ and ImGui. Explain what they are:
	- C++ is a language, very performance focused, but complicated, development takes time. It's what most graphics apps are written in: Gimp, Inkscape, Krita, Blender, etc. (TODO check these facts)
	- Dear ImGui: code library, because we don't want to write that ourselves, it's a very complicated topic to get everything right. Some people spend their entire life building a UI framework, and I don't want to do that because I have an app to build!
	  Dear ImGui is very good for simple UIs, very easy and enjoyable to use. But for complex widgets / layout you have to implement them manually, which is time-consuming
- I wanted to rewrite because I had big UIs planned (show wireframes of Nodes Menu, Lanchpad, etc.)
- First I considered keeping the existing C++ code and just changing UI framework:
	- Add clay on top of ImGui, but too young and missing essential features (flex-wrap)
	- Use electron and do a C++ native plugin, seemed complicated and something I would have to carry and deal with forever and it would make everything more complicated (debugging, etc.) and I didn't want to add cruft on my app.
		- TODO explain what Electron is, that most apps use that today
	- TODO quickly mention Qt, Juce (and others?) Too old for me, many problems in those frameworks 
	- Then I realised that changing language was not a bad thing, since I wanted to redo most systems anyways, and Rust was very tempting (TODO explain what Rust is) (and it's not the subject of this talk, but after using Rust for 6 months, I really don't want to go back to C++! Come talk to me if you want to know why I fell in love with Rust) (NB: I first considered Rust because I saw Tauri, a lightweight alternative to Electron. And then fell in love with rust)
- So now, after trying Rust for a while, I'm convinced that I want my backend to be written in Rust, so let's explore the UI frameworks in Rust! Also I really wanted HTML/CSS because it's powerful, easy to use (some people might disagree, but for complex layouts it's much better than ImGui!), (and the nice bonus is that it's easier for open-source contributors since most people know HTML/CSS). We will see if we keep HTML/CSS in the end, but that was my desire at least
	- Tauri
	- Dioxus
	- Iced
	- TODO more? (slint, egui, yew, gpui, etc.)
- **Iced** => very very nice and simple, amazing wgpu integration. BUT I tried implementing a node graph UI, and they have a cool canvas API, but I couldn't reuse normal Iced widgets, I tried but it was getting complicated, and performance not amazing. (Same as ImGui, it works, but all libs who tried have some limitations (can't zoom, or can zoom but can have most ImGui widgets in the graph)) Whereas CSS with the transform 2D feature works perfectly and you can reuse all normal widgets, and scale + translate them seamlessly. Also nodes menu: only browsers have lazy loading of images ; I could have implemented my own optimizations, it's decently easy if images all have fixed size, but in more complex scenarios it gets complicated. In browsers it just works.
- End with a recap of the **big** pros and cons of each Rust framework (just mention the big ones, as I think this is what people should use to decide (then maybe make an extra slide of the nice bonuses (eg ease of conversion Figma/Penpot->Code (maybe it's more important for some projects than it was for me))))
	- Show the egui readme, their goals and non-goals, very different from the web (especially they are not good for "advanced and flexible layouts") => I just need grid and flebox and auto-wrapping

### Final talk (1 hour long, I had to shorten it a lot)

- "Exploring modern UI frameworks"
- Hi everyony, my name is Jules and I am the creator of Coollab, which is a node-based software to create all kinds of generative / abstract / funky visuals in realtime
- Before we start I want to thank all of you, esp those who make the conference happen, I love LGM, meeting new people, discussing with all of you, it's always a blast
- Anyways let's get started, so why did i spend the last few months researching many of the existing UI frameworks and testing them all
- We were starting to reach some limitations in Coollab. We currently use Dear ImGui for our UI. And don't get me wrong, Dear ImGui is an amazing library: it's very easy to use, you got all the typical widgets you might want for a graphics / editor app, and it's very easy to create your own widgets if you need to. It also has a great ecosystem of extensions, so for for our example the UI of the nodes graph is done by a extension library that comes on top of ImGui
- So what was the problem then? The one thing ImGui is not good at is layouting: even spacing, centering, wrapping to next line when you overflow etc. Silly example: aligning the "Debug" menu to the right (and it gets even more complicated in Coollab). It worked for a while, but what killed me was when i started to redesign our nodes menu
- Its a big long list, it overflows the slide because it also overflows the Coollab window, and its just a wall of text. I wanted thumbnails, and nicer large layout, etc
- I was starting to realize this would be very painful to do in ImGui (also no lazy loading of images), and also we had just finished revamping our website, so I had done some React, and I really enjoyed it, and it kinda made me realize the problems of ImGui and how much nicer the life could if i has something like html/css.
- We are gonna talk about the web technologies, but first the solution I tried was Clay, because it would integrate on top of my ImGui UI and wouldn't require me to rewrite the whole UI with a new framework which would be a lot of work.
- Clay is very neat, integrated it in an hour, it just worked. Also written in C, apparently very high performance. BUT cannot do overflow-wrap. And also I'm not gonna lie, I had tested web techs and styling is much better there. It's clearly not as important as layout, especially for a "work" app, we are not a marketing website we need to be very fancy and catchy, and you could even argue that something simple is even better so you can focus on your work. Still, there are some things like drop shadows that are missing in Dear ImGui, and my designer wanted them and I had to postpone it because there is an open issue in ImGui but nothing yet.
- Now the elephant in the room: the web, or i should say web technologies, ie html/css (and the javascript frameworks that you can add on top). Because you don't need to make a website / webapp to use html/css, you can also make a normal desktop app, there are tools, the most famous one is Electron, used by VSCode, Discord, and many others. It makes sense that many people are using these technologies, the web is arguably the most used, most mature, many people know hot to use it, there is a builtin feature for basically everything, Figma integration. It's very powerful, very quick to develop, also HOT RELOADING is a big thing, saves a lot of time. Web also has some drawbacks, we will talk about it later, but I mean there's a good reason why so many people use it, so this was the next thing on my radar.
- Also this opens a pandoras box, because I have to rewrite at least one part of the app (the whole UI, ~50% of the code), maybe I keep the current engine part of the codebase, which is in C++, and then do the UI with Electron, but it wants javascript as the backend, it can also support nattive plugins written in C++, but it seemed clunky and I was concerned it would make the whole development, especillay debugging, experience worse on a day to day basis. So maybe I also rewrite the engine in javascript to integrate nicely with electron ? (I could because most of the perf is on the GPU so C++ vs JS would not be too big of a difference in my case ,and also kind of intersting to take this opportunity to rewrite in another language, because i loave C++ but at the same time it comes with own set of problems and querks.), or maybe I use something other than electron ? There are some alternatives that do basically the same thing: frontend in html/css, and backend in whatever language. There was another one that was also JS, but lighterweight than electron, also some in C++ Ultralight, Sciter (but they both are paid/proprietary). And also CEF, basically chromium, complex setup but could definitely work. I know that this is what Graphite use. So there was some options in C++, a bit complex, but could definitely have worked. BUT doesn't matter because one caught my eyes: Tauri
- Tauri is electron but with a backend in rust, and also more lightweight than electron. For those who don't know, Rust is basically a language that aims to be a better C++. Same kind of language (low level, perfomant), but designed in 2015, 25 years after C++, so fixes lots of the quicks, improves with things we learnt in the fex decades of inventing prog languages. And, spoiler i want the rust road, i can tell from experience that it's indeed much nicer than C++.
- Tauri is : Rust backend, normal web frontend with whichever tech, and then they communicate via IPC, it's two separate processes. Lighterweight bc Electron embeds CEF, Tauri uses webview aleready installed on the system
- Tauri is lovely, very well done etc BUT communication between back and front is annoying to setup: Two different languages, so you duplicate the types, and you constantly send info between the two to update on every change. And in my case both back and front could make changes
- I think tauri is not good for my use case, but amazing if you want to do your full app in the frontend in js, and only use Rust for the perf where it matters, to do some heavy computations, but don't keep any state in Rust!
- Also big problem with displaying images !
- Next up : Dioxus! Similar to Tauri: the big difference: the frontend is also in Rust. And also, they have plan to have a native lightweight html/css renderer, allowing integration with gpu textures and avoiding the image hacks. One problem to note (and why I tried Tauri first): not much of an ecosystem of libraries (nothing compared to web, and even imgui has a ton) Dioxus has like a dozen of extra widgets done externally.
- Worked well, started making another prototype
- BUT, one last time, big problem I realized
- I tried every rust ui framework after i was convinced by tauri, iced is pretty cool (but very hard to make a node graph where you can zoom in and reuse the existing widgets, only canvas drawing api), but they are all reactive, so they all have the same problem that dioxus has. I realized that I really wanted an immediate-mode GUI, and so egui was my only alternative (there is also bindings for dear imgui in rust, but I chose egui because it solves the layout problems)
- So that's it, i think for me eguiis gonna do it (it's very recent), it has problems but they are manageable now let's recap
  
- Okay, so that was my long story of my journey, so what did I learn, what are the takeaways
	- have to accept some trade-offs
	- big table of the essential pros and cons (ignore the small pluses and minuses)
	- mostly for greenfield projectrs, rewriting is a big thing you should not do lightly. Maybe for existing projects consider Clay it's very good ! Or maybe "just" rewrite the UI using CEF or Ultralight ?

## Workshop

Same as [[Workshop Peckham Digital 2025]] + I showed how to create custom nodes since there were many devs in the audience + I prepared a image with text to showcase the Mask to Shape node

## Mail: LGM presentation and workshop proposal

Hi! Thank you very much for organizing LGM this year again! 🙏 I would like to propose a presentation and a workshop!  
  
**Presentation**: "Exploring modern UI frameworks"  
  
We recently felt the need to change the UI framework we use in Coollab. In this talk we are going to explore the reasons why we wanted to change, the options we considered, and their pros and cons on a variety of criteria (speed of development, performance, etc.). And explain why we ended up going with Tauri, a framework similar to a lightweight Electron, with Rust as a backend and web technologies as a frontend.  
  
**Workshop**: "Making real-time generative visuals with Coollab"  
  
In this workshop you will learn the basics of Coollab, a node-based software designed to be very easy to use, yet very powerful. We will explore the various types of effects (image generators, shapes, 3D, distortions, post-processing, etc.), and then learn how to make your scene react to audio! The explanations will be followed by some practice time, where participants will create their own procedural music video based on a short music excerpt.  
  
Participants should bring a laptop with [Coollab](https://coollab-art.com/) installed, and ideally some earphones. No prior experience required.  
For the room I just need a screen/video-projector with an HDMI cable.  

**Bio**:

Jules Fouchy is a graphics programmer and amateur artist / VJ. They created Coollab 5 years ago and have been working on it in their spare time ever since. They worked at Spiders (a video game company) as a graphics engineer on their game engine, and are now working at Smode, a Media Server for concerts, shows and TV. They also occasionally teach programming and math at university.  
  
**Contact**: xxx.xxx@gmail.com, +33 7 xx xx xx xx 

Best regards,
Jules
### Talk (20 minutes)

### Workshop (1-2 hours)

>If you propose a workshop, let us know what you expect participants to bring, in terms of both prior experience and required items (sketchbook, laptop with which applications installed, etc.) and what technical requirements you have for your room.

It's also a discussion time, so please feel free to interrupt me and ask as many questions as you want!