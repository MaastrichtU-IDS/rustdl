import java.io.*;import java.util.*;import java.util.concurrent.*;import java.util.stream.*;import org.semanticweb.owlapi.apibinding.OWLManager;import org.semanticweb.owlapi.model.*;import org.semanticweb.owlapi.modularity.*;
import uk.ac.manchester.cs.owlapi.modularity.*;
// args: ontology, queries (IRI, or sub TAB sup), part, parts. HermiT on the BOT-locality module of the left class:
// satisfiability of the class, or of (sub and not sup). A module is a subset of the ontology, so "false" (= entailed) carries over.
public class Mod{public static void main(String[] a)throws Exception{var m=OWLManager.createOWLOntologyManager();var df=m.getOWLDataFactory();var o=m.loadOntologyFromOntologyDocument(new File(a[0]));
 int p=Integer.parseInt(a[2]),n=Integer.parseInt(a[3]);var ex=new SyntacticLocalityModuleExtractor(m,o,ModuleType.BOT);
 var cfg=new org.semanticweb.HermiT.Configuration();cfg.individualTaskTimeout=Integer.parseInt(a[4])*1000;
 var L=java.nio.file.Files.readAllLines(java.nio.file.Path.of(a[1]));
 for(int i=p;i<L.size();i+=n){var v=L.get(i).split("\t");var c=df.getOWLClass(IRI.create(v[0]));Set<OWLEntity> sig=new HashSet<>();sig.add(c);if(v.length>1)sig.add(df.getOWLClass(IRI.create(v[1])));
 long t=System.nanoTime();String r;int sz=0;try{var ax=ex.extract(sig);sz=ax.size();var mm=OWLManager.createOWLOntologyManager();var mo=mm.createOntology(ax);
 var h=new org.semanticweb.HermiT.Reasoner(cfg,mo);r=""+h.isSatisfiable(v.length>1?df.getOWLObjectIntersectionOf(c,df.getOWLObjectComplementOf(df.getOWLClass(IRI.create(v[1])))):c);h.dispose();}catch(Throwable e){r=e.getClass().getSimpleName();}
 System.out.println(L.get(i)+"\t#"+r+"\t"+sz+"\t"+(System.nanoTime()-t)/1000000);System.out.flush();}}}
